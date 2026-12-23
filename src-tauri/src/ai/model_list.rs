//! Model ids that a provider lists for the user's key, for the model picker of each route in
//! Settings -> AI Models. The calls are the same model-list endpoints that "Test" reads.

use crate::ai::custom_request;
use crate::config::secrets::redact_sensitive_tokens;
use crate::config::settings::{CustomAdvanced, LlmProviderId};
use serde_json::Value;
use std::time::Duration;

const GEMINI_MODELS_URL: &str =
    "https://generativelanguage.googleapis.com/v1beta/models?pageSize=1000";
const ANTHROPIC_MODELS_URL: &str = "https://api.anthropic.com/v1/models?limit=1000";

/// Ids that never answer a chat request (speech, embeddings, images, moderation).
const NOT_CHAT_MODEL_PARTS: &[&str] = &[
    "whisper",
    "tts",
    "embed",
    "moderation",
    "dall-e",
    "transcribe",
    "realtime",
    "guard",
];

/// Address of the model list for one provider. `base_url` is used for Ollama and Custom only.
pub fn models_url(provider: LlmProviderId, base_url: Option<&str>) -> Result<String, String> {
    let base = base_url.map(str::trim).filter(|s| !s.is_empty());
    Ok(match provider {
        LlmProviderId::Gemini => GEMINI_MODELS_URL.to_string(),
        LlmProviderId::Groq => "https://api.groq.com/openai/v1/models".to_string(),
        LlmProviderId::Openrouter => "https://openrouter.ai/api/v1/models".to_string(),
        LlmProviderId::Openai => "https://api.openai.com/v1/models".to_string(),
        LlmProviderId::Anthropic => ANTHROPIC_MODELS_URL.to_string(),
        LlmProviderId::Ollama => {
            let raw = base.unwrap_or("http://127.0.0.1:11434");
            let cleaned = crate::ai::providers::base_url_without_query_or_fragment(raw);
            crate::ai::providers::sanitized_http_base(&cleaned)?;
            let base = cleaned.strip_suffix("/v1").unwrap_or(&cleaned);
            format!("{base}/api/tags")
        }
        LlmProviderId::Custom => {
            let raw = crate::ai::providers::custom_base_url(base)
                .ok_or_else(|| "Set the Custom Base URL first".to_string())?;
            let base = crate::ai::providers::base_url_without_query_or_fragment(raw);
            let base = base.strip_suffix("/chat/completions").unwrap_or(&base);
            format!("{base}/models")
        }
    })
}

const MAX_MODEL_LIST_BYTES: usize = 4 * 1024 * 1024;

/// The model-list request and its response wait. Only the Custom route uses its Advanced
/// settings: the key header, the extra headers and the wait for the whole request.
fn models_request(
    client: &reqwest::Client,
    provider: LlmProviderId,
    url: &str,
    key: Option<&str>,
    advanced: &CustomAdvanced,
) -> Result<(reqwest::RequestBuilder, Option<Duration>), String> {
    let mut req = client.get(url);
    if let Some(custom) = custom_request::for_provider(provider, advanced)? {
        req = custom.apply_headers(req, key)?;
        if let Some(wait) = custom.timeout() {
            req = req.timeout(wait);
        }
        return Ok((req, custom.timeout()));
    }
    if let Some(key) = key {
        req = match provider {
            LlmProviderId::Gemini => {
                let value = crate::config::secrets::sensitive_header_value(key)
                    .ok_or_else(|| "API key contains invalid header characters".to_string())?;
                req.header("x-goog-api-key", value)
            }
            LlmProviderId::Anthropic => {
                let value = crate::config::secrets::sensitive_header_value(key)
                    .ok_or_else(|| "API key contains invalid header characters".to_string())?;
                req.header("x-api-key", value)
                    .header("anthropic-version", "2023-06-01")
            }
            LlmProviderId::Ollama => req,
            _ => req.bearer_auth(key),
        };
    }
    Ok((req, None))
}

/// Loads the chat model ids that the provider lists, sorted. `advanced` is used only by the
/// Custom route.
pub async fn list_provider_models(
    client: &reqwest::Client,
    provider: LlmProviderId,
    base_url: Option<&str>,
    api_key: Option<&str>,
    advanced: &CustomAdvanced,
) -> Result<Vec<String>, String> {
    let key = api_key.map(str::trim).filter(|k| !k.is_empty());
    let needs_key = !matches!(
        provider,
        LlmProviderId::Openrouter | LlmProviderId::Ollama | LlmProviderId::Custom
    );
    if needs_key && key.is_none() {
        return Err("No API key: paste a key or save one first".to_string());
    }
    let url = models_url(provider, base_url)?;
    let (req, wait) = models_request(client, provider, &url, key, advanced)
        .map_err(|e| redact_sensitive_tokens(&e))?;
    let res = req.send().await.map_err(|e| {
        redact_sensitive_tokens(&match wait {
            Some(wait) if e.is_timeout() => custom_request::no_reply_error(wait),
            _ => format!("Could not reach {url}: {e}"),
        })
    })?;
    let status = res.status();
    if !status.is_success() {
        let body = crate::ai::providers::read_error_body_capped(res, 65_536).await;
        let snippet: String = body.chars().take(160).collect();
        return Err(redact_sensitive_tokens(&format!(
            "HTTP {status}: {snippet}"
        )));
    }
    let body = crate::ai::providers::read_success_body_capped(res, MAX_MODEL_LIST_BYTES)
        .await
        .map_err(|e| redact_sensitive_tokens(&e))?;
    parse_model_ids(provider, &body)
}

/// Reads the model ids from a model-list reply: Gemini `models[].name` (only models that can
/// generate content), Ollama `models[].name`, and the OpenAI-style `data[].id` for the others.
pub fn parse_model_ids(provider: LlmProviderId, body: &str) -> Result<Vec<String>, String> {
    let json: Value = serde_json::from_str(body).map_err(|_| {
        "The server answered, but not with a model list. Check the Base URL.".to_string()
    })?;
    let mut ids: Vec<String> = match provider {
        LlmProviderId::Gemini => array(&json, "models")
            .filter(|m| {
                m["supportedGenerationMethods"]
                    .as_array()
                    .is_some_and(|ms| ms.iter().any(|x| x == "generateContent"))
            })
            .filter_map(|m| m["name"].as_str())
            .map(|name| name.strip_prefix("models/").unwrap_or(name).to_string())
            .collect(),
        LlmProviderId::Ollama => array(&json, "models")
            .filter_map(|m| m["name"].as_str().or_else(|| m["model"].as_str()))
            .map(str::to_string)
            .collect(),
        _ => {
            let items: Vec<&Value> = if let Some(top) = json.as_array() {
                top.iter().collect()
            } else if json.get("data").is_some() {
                array(&json, "data").collect()
            } else {
                array(&json, "models").collect()
            };
            items
                .into_iter()
                .filter_map(|m| m["id"].as_str().or_else(|| m["name"].as_str()))
                .filter(|id| is_chat_model(id))
                .map(str::to_string)
                .collect()
        }
    };
    ids.retain(|id| !id.trim().is_empty());
    ids.sort();
    ids.dedup();
    Ok(ids)
}

fn array<'a>(json: &'a Value, key: &str) -> impl Iterator<Item = &'a Value> {
    json[key].as_array().into_iter().flatten()
}

fn is_chat_model(id: &str) -> bool {
    let lower = id.to_ascii_lowercase();
    !NOT_CHAT_MODEL_PARTS.iter().any(|part| lower.contains(part))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gemini_list_keeps_only_models_that_generate_content() {
        let body = r#"{"models":[
            {"name":"models/gemini-2.5-flash","supportedGenerationMethods":["generateContent","countTokens"]},
            {"name":"models/text-embedding-004","supportedGenerationMethods":["embedContent"]},
            {"name":"models/gemini-2.5-pro","supportedGenerationMethods":["generateContent"]}
        ]}"#;
        assert_eq!(
            parse_model_ids(LlmProviderId::Gemini, body).unwrap(),
            vec!["gemini-2.5-flash", "gemini-2.5-pro"]
        );
    }

    #[test]
    fn openai_style_list_drops_speech_and_embedding_models_and_sorts() {
        let body = r#"{"object":"list","data":[
            {"id":"openai/gpt-oss-120b"},{"id":"whisper-large-v3"},{"id":"llama-3.1-8b-instant"},
            {"id":"meta-llama/llama-guard-4-12b"},{"id":"playai-tts"},{"id":"llama-3.1-8b-instant"}
        ]}"#;
        assert_eq!(
            parse_model_ids(LlmProviderId::Groq, body).unwrap(),
            vec!["llama-3.1-8b-instant", "openai/gpt-oss-120b"]
        );
        let anthropic =
            r#"{"data":[{"id":"claude-sonnet-4-20250514","type":"model"}],"has_more":false}"#;
        assert_eq!(
            parse_model_ids(LlmProviderId::Anthropic, anthropic).unwrap(),
            vec!["claude-sonnet-4-20250514"]
        );
    }

    #[test]
    fn ollama_and_custom_server_lists() {
        let ollama = r#"{"models":[{"name":"qwen2.5-coder:7b","model":"qwen2.5-coder:7b"},{"model":"llama3.2:latest"}]}"#;
        assert_eq!(
            parse_model_ids(LlmProviderId::Ollama, ollama).unwrap(),
            vec!["llama3.2:latest", "qwen2.5-coder:7b"]
        );
        let bare_array = r#"[{"id":"local-model"}]"#;
        assert_eq!(
            parse_model_ids(LlmProviderId::Custom, bare_array).unwrap(),
            vec!["local-model"]
        );
    }

    #[test]
    fn web_page_is_not_a_model_list() {
        let err =
            parse_model_ids(LlmProviderId::Custom, "<!doctype html><html></html>").unwrap_err();
        assert!(err.contains("not with a model list"), "{err}");
    }

    #[test]
    fn list_addresses_follow_the_base_url() {
        assert_eq!(
            models_url(
                LlmProviderId::Custom,
                Some("https://llm.example.org/v1/chat/completions/")
            )
            .unwrap(),
            "https://llm.example.org/v1/models"
        );
        assert_eq!(
            models_url(LlmProviderId::Ollama, Some("http://127.0.0.1:11434/v1")).unwrap(),
            "http://127.0.0.1:11434/api/tags"
        );
        assert!(models_url(LlmProviderId::Custom, Some("https://api.example.com/v1")).is_err());
        assert!(models_url(LlmProviderId::Custom, None).is_err());
        // Query strings and fragments in pasted Base URLs never swallow appended paths.
        assert_eq!(
            models_url(
                LlmProviderId::Custom,
                Some("https://llm.example.org/v1/chat/completions?token=abc#frag")
            )
            .unwrap(),
            "https://llm.example.org/v1/models"
        );
        assert_eq!(
            crate::ai::providers::endpoint_for_provider(
                LlmProviderId::Custom,
                Some("https://llm.example.org/v1?token=abc"),
                "m"
            ),
            "https://llm.example.org/v1/chat/completions"
        );
        assert_eq!(
            crate::ai::providers::endpoint_for_provider(
                LlmProviderId::Gemini,
                None,
                "gemini-2.5-flash"
            ),
            "https://generativelanguage.googleapis.com/v1beta/models/gemini-2.5-flash:streamGenerateContent?alt=sse"
        );
        assert_eq!(
            crate::ai::providers::endpoint_for_provider(LlmProviderId::Gemini, None, "a/b?c"),
            "https://generativelanguage.googleapis.com/v1beta/models/a%2Fb%3Fc:streamGenerateContent?alt=sse"
        );
        // Link-local metadata hosts and URL userinfo are refused.
        assert!(models_url(LlmProviderId::Ollama, Some("http://169.254.169.254")).is_err());
        assert!(
            crate::ai::providers::custom_base_url(Some("http://169.254.169.254/latest/meta-data"))
                .is_none()
        );
        assert!(
            crate::ai::providers::custom_base_url(Some(
                "http://metadata.google.internal/computeMetadata/v1"
            ))
            .is_none()
        );
        assert!(
            crate::ai::providers::custom_base_url(Some("https://user:pw@llm.example.org/v1"))
                .is_none()
        );
        assert!(crate::ai::providers::custom_base_url(Some("http://192.168.1.50:11434")).is_some());
    }

    fn changed_advanced() -> CustomAdvanced {
        use crate::config::settings::{CustomHeader, CustomKeyHeader};
        CustomAdvanced {
            user_agent: "my-app/1.0".to_string(),
            key_header: CustomKeyHeader::NoKey,
            extra_headers: vec![CustomHeader {
                name: "X-Name".to_string(),
                value: "value".to_string(),
            }],
            timeout_secs: Some(20),
            ..Default::default()
        }
    }

    #[test]
    fn custom_model_list_request_has_the_advanced_settings() {
        let client = reqwest::Client::new();
        let (req, wait) = models_request(
            &client,
            LlmProviderId::Custom,
            "https://llm.internal/v1/models",
            Some("key-123"),
            &changed_advanced(),
        )
        .unwrap();
        let req = req.build().unwrap();
        assert_eq!(req.headers()["x-name"], "value");
        assert_eq!(req.headers()["user-agent"], "my-app/1.0");
        assert!(
            req.headers().get("authorization").is_none(),
            "key header is off"
        );
        assert_eq!(req.timeout(), Some(&Duration::from_secs(20)));
        assert_eq!(wait, Some(Duration::from_secs(20)));
    }

    #[test]
    fn other_model_list_requests_ignore_the_advanced_settings() {
        let client = reqwest::Client::new();
        for provider in [
            LlmProviderId::Gemini,
            LlmProviderId::Groq,
            LlmProviderId::Openrouter,
            LlmProviderId::Openai,
            LlmProviderId::Anthropic,
            LlmProviderId::Ollama,
        ] {
            let url = models_url(provider, None).unwrap();
            let build = |advanced: &CustomAdvanced| {
                let (req, wait) =
                    models_request(&client, provider, &url, Some("key-123"), advanced).unwrap();
                (req.build().unwrap(), wait)
            };
            let (with, with_wait) = build(&changed_advanced());
            let (without, _) = build(&CustomAdvanced::default());
            assert_eq!(with.headers(), without.headers(), "{provider:?}");
            assert!(with.headers().get("x-name").is_none());
            assert!(with.headers().get("user-agent").is_none());
            assert_eq!(with.timeout(), None);
            assert_eq!(with_wait, None);
        }
    }
}
