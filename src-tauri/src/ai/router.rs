use crate::ai::providers::{InferenceRequest, custom_base_url, stream_provider_response};
use crate::ai::sanitizer::StreamSanitizer;
use crate::config::secrets::{has_api_key, load_api_key, redact_sensitive_tokens};
use crate::config::settings::{LlmProviderId, ProviderRoute};
use serde::Serialize;
use std::time::Instant;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StreamDelta {
    pub request_id: String,
    pub kind: &'static str,
    pub provider: Option<String>,
    pub model: Option<String>,
    pub text: Option<String>,
    pub error: Option<String>,
    pub latency_ms: Option<u64>,
}

pub(crate) fn provider_name(id: LlmProviderId) -> &'static str {
    match id {
        LlmProviderId::Gemini => "gemini",
        LlmProviderId::Groq => "groq",
        LlmProviderId::Openrouter => "openrouter",
        LlmProviderId::Openai => "openai",
        LlmProviderId::Anthropic => "anthropic",
        LlmProviderId::Ollama => "ollama",
        LlmProviderId::Custom => "custom",
    }
}

fn provider_label(id: LlmProviderId) -> &'static str {
    match id {
        LlmProviderId::Gemini => "Gemini",
        LlmProviderId::Groq => "Groq",
        LlmProviderId::Openrouter => "OpenRouter",
        LlmProviderId::Openai => "OpenAI",
        LlmProviderId::Anthropic => "Anthropic",
        LlmProviderId::Ollama => "Ollama",
        LlmProviderId::Custom => "Custom",
    }
}

/// Only configured routes with a model may receive a question.
fn route_is_usable<F>(route: &ProviderRoute, has_key: &F) -> bool
where
    F: Fn(LlmProviderId) -> bool,
{
    if route.model.trim().is_empty() {
        return false;
    }
    match route.provider {
        LlmProviderId::Ollama => route
            .base_url
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .is_none_or(|base| {
                reqwest::Url::parse(base)
                    .is_ok_and(|url| matches!(url.scheme(), "http" | "https") && url.has_host())
            }),
        LlmProviderId::Custom => custom_base_url(route.base_url.as_deref()).is_some(),
        other => has_key(other),
    }
}

/// Credentials never imply consent. Disabled routes cannot receive requests or retries.
pub fn select_candidate_routes_with<F>(routes: &[ProviderRoute], has_key: F) -> Vec<ProviderRoute>
where
    F: Fn(LlmProviderId) -> bool,
{
    routes
        .iter()
        .filter(|r| r.enabled && route_is_usable(r, &has_key))
        .cloned()
        .collect()
}

pub fn local_endpoint(provider: LlmProviderId, base_url: Option<&str>) -> bool {
    let raw = match provider {
        LlmProviderId::Ollama => base_url
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .unwrap_or("http://127.0.0.1:11434"),
        LlmProviderId::Custom => custom_base_url(base_url).unwrap_or_default(),
        _ => return false,
    };
    let Ok(url) = reqwest::Url::parse(raw) else {
        return false;
    };
    if !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return false;
    }
    let host = url.host_str().unwrap_or_default().trim_matches(['[', ']']);
    host == "localhost"
        || host
            .parse::<std::net::IpAddr>()
            .is_ok_and(|addr| addr.is_loopback())
}

/// Review uses the same filtered candidates as failover, without exposing URL
/// credentials, query strings or any provider secrets.
pub fn destinations(routes: &[ProviderRoute]) -> Vec<String> {
    select_candidate_routes_with(routes, |p| has_api_key(provider_name(p)))
        .into_iter()
        .map(|route| {
            let url = crate::ai::providers::endpoint_for_provider(
                route.provider,
                route.base_url.as_deref(),
                &route.model,
            );
            let origin = reqwest::Url::parse(&url)
                .map(|u| u.origin().ascii_serialization())
                .unwrap_or_else(|_| "invalid address".into());
            format!(
                "{} · {} · {origin}",
                provider_label(route.provider),
                route.model
            )
        })
        .collect()
}

pub fn ai_routes_readiness_error_with<F>(routes: &[ProviderRoute], has_key: F) -> Option<String>
where
    F: Fn(LlmProviderId) -> bool,
{
    if !routes.iter().any(|route| route.enabled) {
        return Some(
            "No AI provider enabled. Enable a model in Settings -> AI Models.".to_string(),
        );
    }
    if routes
        .iter()
        .any(|route| route.enabled && route_is_usable(route, &has_key))
    {
        return None;
    }
    let primary_route = routes.iter().find(|r| r.enabled).unwrap_or(&routes[0]);
    let primary = provider_label(primary_route.provider);
    if primary_route.model.trim().is_empty() {
        return Some(format!(
            "Set a model name for {primary} in Settings -> AI Models."
        ));
    }
    if matches!(
        primary_route.provider,
        LlmProviderId::Ollama | LlmProviderId::Custom
    ) {
        return Some(format!(
            "Set a valid {primary} Base URL in Settings -> AI Models."
        ));
    }
    Some(format!(
        "AI API key not set ({primary}). Open Settings -> AI Models to add a key or enable Ollama."
    ))
}

/// Readiness uses the same enabled routes as request dispatch.
pub fn ai_routes_readiness_error(routes: &[ProviderRoute]) -> Option<String> {
    ai_routes_readiness_error_with(routes, |p| has_api_key(provider_name(p)))
}

/// Runs streaming inference across enabled routes in priority order with pre-token failover.
pub async fn run_with_failover<F>(
    client: &reqwest::Client,
    routes: &[ProviderRoute],
    request_id: &str,
    req: &InferenceRequest,
    job: &crate::work::Job,
    local_only: bool,
    mut emit: F,
) -> Result<(), String>
where
    F: FnMut(StreamDelta),
{
    // Filter by enabled/model/endpoint validity without credential-store reads;
    // each candidate's key is loaded at most once inside the loop below. When
    // `local_only` is on, stored keys are never read for provider fallback.
    let candidates = select_candidate_routes_with(routes, |_| true);
    if candidates.is_empty() {
        return Err("No AI providers configured".to_string());
    }

    let mut errors = Vec::new();
    let mut emitted_start = false;

    for route in candidates {
        job.check()?;
        if local_only && !local_endpoint(route.provider, route.base_url.as_deref()) {
            continue;
        }
        let p_name = provider_name(route.provider);
        let mut key = if route.provider == LlmProviderId::Ollama || local_only {
            None
        } else {
            load_api_key(p_name)
        };
        if key.is_none()
            && route.provider != LlmProviderId::Ollama
            && route.provider != LlmProviderId::Custom
        {
            errors.push(format!("{p_name}: no API key stored"));
            continue;
        }

        let started = Instant::now();
        let mut sanitizer = StreamSanitizer::default();
        let mut emitted_any = false;
        let mut first_token_ms: Option<u64> = None;

        if !emitted_start {
            emitted_start = true;
            emit(StreamDelta {
                request_id: request_id.to_string(),
                kind: "start",
                provider: Some(p_name.to_string()),
                model: Some(route.model.clone()),
                text: None,
                error: None,
                latency_ms: None,
            });
        }

        if let Err(err) = job.check() {
            if let Some(value) = key.as_mut() {
                crate::config::secrets::zeroize_string(value);
            }
            return Err(err);
        }
        let result = stream_provider_response(
            client,
            route.provider,
            &route.model,
            route.base_url.as_deref(),
            key.as_deref(),
            &route.advanced,
            req,
            |raw| {
                let clean = sanitizer.push(raw);
                if !clean.is_empty() {
                    emitted_any = true;
                    if first_token_ms.is_none() {
                        first_token_ms = Some(started.elapsed().as_millis() as u64);
                    }
                    emit(StreamDelta {
                        request_id: request_id.to_string(),
                        kind: "chunk",
                        provider: Some(p_name.to_string()),
                        model: Some(route.model.clone()),
                        text: Some(clean),
                        error: None,
                        latency_ms: first_token_ms,
                    });
                }
            },
        )
        .await;
        if let Some(value) = key.as_mut() {
            crate::config::secrets::zeroize_string(value);
        }

        match result {
            Ok(()) => {
                let tail = sanitizer.flush();
                if !tail.is_empty() {
                    emit(StreamDelta {
                        request_id: request_id.to_string(),
                        kind: "chunk",
                        provider: Some(p_name.to_string()),
                        model: Some(route.model.clone()),
                        text: Some(tail),
                        error: None,
                        latency_ms: first_token_ms,
                    });
                }
                emit(StreamDelta {
                    request_id: request_id.to_string(),
                    kind: "done",
                    provider: Some(p_name.to_string()),
                    model: Some(route.model.clone()),
                    text: None,
                    error: None,
                    latency_ms: Some(
                        first_token_ms.unwrap_or_else(|| started.elapsed().as_millis() as u64),
                    ),
                });
                return Ok(());
            }
            Err(err) => {
                let safe_err = redact_sensitive_tokens(&err);
                if emitted_any {
                    emit(StreamDelta {
                        request_id: request_id.to_string(),
                        kind: "error",
                        provider: Some(p_name.to_string()),
                        model: Some(route.model.clone()),
                        text: None,
                        error: Some(safe_err.clone()),
                        latency_ms: first_token_ms,
                    });
                    return Err(safe_err);
                }
                errors.push(format!("{p_name}: {safe_err}"));
            }
        }
    }

    let combined = format!("All AI routes failed: {}", errors.join(" | "));
    emit(StreamDelta {
        request_id: request_id.to_string(),
        kind: "error",
        provider: None,
        model: None,
        text: None,
        error: Some(combined.clone()),
        latency_ms: None,
    });
    Err(combined)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::settings::{CustomAdvanced, CustomKeyHeader};

    fn route(provider: LlmProviderId, base_url: Option<&str>, enabled: bool) -> ProviderRoute {
        ProviderRoute {
            provider,
            model: "model".to_string(),
            base_url: base_url.map(str::to_string),
            enabled,
            advanced: CustomAdvanced::default(),
        }
    }

    fn sample_request() -> InferenceRequest {
        InferenceRequest {
            system_prompt: "Only role allowed".into(),
            history: vec![],
            user_prompt: "sample-question".into(),
            image_jpeg: None,
        }
    }

    async fn local_route(enabled: bool) -> (ProviderRoute, tokio::net::TcpListener) {
        let socket = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", socket.local_addr().unwrap());
        (route(LlmProviderId::Ollama, Some(&base), enabled), socket)
    }

    async fn reply(socket: &tokio::net::TcpListener, status: &str, body: &str) -> String {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let (mut conn, _) =
            tokio::time::timeout(std::time::Duration::from_secs(4), socket.accept())
                .await
                .unwrap()
                .unwrap();
        let mut buffer = [0u8; 8192];
        let mut received = String::new();
        while !received.contains("sample-question") {
            let n = conn.read(&mut buffer).await.unwrap();
            assert_ne!(n, 0);
            received.push_str(&String::from_utf8_lossy(&buffer[..n]));
        }
        let response = format!(
            "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        conn.write_all(response.as_bytes()).await.unwrap();
        received
    }

    #[tokio::test]
    async fn profile_consent_controls_the_primary_and_fallback_wire_bodies() {
        use crate::skills::profile::{CandidateProfile, ProfileSelection};
        let profile = CandidateProfile {
            resume_summary: "resume-test-marker".into(),
            target_role: "role-test-marker".into(),
            job_description: "job-test-marker".into(),
        };
        let client = crate::pipeline::local_client(std::time::Duration::from_secs(4)).unwrap();
        for bits in 0..8 {
            let selected = ProfileSelection {
                resume_summary: bits & 1 != 0,
                target_role: bits & 2 != 0,
                job_description: bits & 4 != 0,
            };
            let mut payload = sample_request();
            payload.system_prompt = crate::skills::loader::resolve_system_prompt(
                None,
                "behavioral",
                "python",
                Some(&profile.selected(selected).to_prompt_context()),
            );
            let (primary, first) = local_route(true).await;
            let (fallback, second) = local_route(true).await;
            let routes = [primary, fallback];
            let job = crate::work::Work::default().background().unwrap();
            let (result, one, two) = tokio::join!(
                run_with_failover(&client, &routes, "id", &payload, &job, false, |_| {}),
                reply(&first, "503 Service Unavailable", "{}"),
                reply(
                    &second,
                    "200 OK",
                    r#"{"choices":[{"message":{"content":"ok"}}]}"#
                )
            );
            result.unwrap();
            for body in [one, two] {
                assert_eq!(
                    body.contains(&profile.resume_summary),
                    selected.resume_summary
                );
                assert_eq!(body.contains(&profile.target_role), selected.target_role);
                assert_eq!(
                    body.contains(&profile.job_description),
                    selected.job_description
                );
                assert!(!body.contains("image_url"));
            }
        }
    }

    #[tokio::test]
    async fn disabled_destination_and_redirect_receive_zero_requests_but_enabled_fallback_runs() {
        let (primary, first) = local_route(true).await;
        let (blocked, second) = local_route(false).await;
        let (fallback, third) = local_route(true).await;
        let redirect = format!(
            "307 Temporary Redirect\r\nLocation: {}/chat",
            blocked.base_url.as_deref().unwrap()
        );
        let client = crate::pipeline::local_client(std::time::Duration::from_secs(4)).unwrap();
        let job = crate::work::Work::default().background().unwrap();
        let mut answer = String::new();
        let routes = [primary, blocked, fallback];
        let payload = sample_request();
        let run = run_with_failover(&client, &routes, "id", &payload, &job, false, |delta| {
            if let Some(text) = delta.text {
                answer.push_str(&text);
            }
        });
        let (result, one, two) = tokio::join!(
            run,
            reply(&first, &redirect, "{}"),
            reply(
                &third,
                "200 OK",
                r#"{"choices":[{"message":{"content":"ok"}}]}"#
            )
        );
        result.unwrap();
        assert_eq!(answer, "ok");
        for body in [one, two] {
            assert!(body.contains("Only role allowed"));
            assert!(!body.contains("image_url"));
        }
        assert!(
            tokio::time::timeout(std::time::Duration::from_millis(60), second.accept())
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn pausing_a_delayed_request_stops_before_the_next_route() {
        let (primary, first) = local_route(true).await;
        let (fallback, second) = local_route(true).await;
        let work = crate::work::Work::default();
        let job = work.begin("delayed", Some("A")).unwrap();
        let client = crate::pipeline::local_client(std::time::Duration::from_secs(4)).unwrap();
        let routes = [primary, fallback];
        let payload = sample_request();
        let run = job.run(run_with_failover(
            &client,
            &routes,
            "delayed",
            &payload,
            &job,
            false,
            |_| {},
        ));
        let (result, ()) = tokio::join!(run, async {
            let (connection, _) =
                tokio::time::timeout(std::time::Duration::from_secs(4), first.accept())
                    .await
                    .unwrap()
                    .unwrap();
            work.set_paused(true);
            drop(connection);
            work.set_paused(false);
        });
        assert_eq!(result.unwrap_err(), crate::work::STOPPED);
        assert!(
            tokio::time::timeout(std::time::Duration::from_millis(60), second.accept())
                .await
                .is_err()
        );
    }

    #[test]
    fn select_candidate_routes_uses_only_active_routes_that_can_run() {
        let routes = vec![
            route(LlmProviderId::Gemini, None, false),
            route(LlmProviderId::Groq, None, true),
        ];
        // Both keys stored: the inactive Gemini route must not get the prompt.
        let picked = select_candidate_routes_with(&routes, |_| true);
        assert_eq!(picked.len(), 1);
        assert_eq!(picked[0].provider, LlmProviderId::Groq);
    }

    #[test]
    fn disabled_stored_key_is_never_a_fallback() {
        let routes = vec![
            route(LlmProviderId::Gemini, None, false),
            route(LlmProviderId::Groq, None, true),
        ];
        let only_disabled = |p| p == LlmProviderId::Gemini;
        assert!(select_candidate_routes_with(&routes, only_disabled).is_empty());
        assert!(ai_routes_readiness_error_with(&routes, only_disabled).is_some());
    }

    #[test]
    fn local_mode_requires_a_loopback_endpoint() {
        for base in [
            "http://localhost:11434",
            "http://127.0.0.1:8000/v1",
            "http://[::1]:1234",
        ] {
            assert!(local_endpoint(LlmProviderId::Custom, Some(base)));
        }
        for base in [
            "http://localhost.example.org",
            "http://localhost@outside.example",
            "file:///tmp/a",
            "https://192.168.1.1",
            "",
        ] {
            assert!(!local_endpoint(LlmProviderId::Custom, Some(base)));
        }
        assert!(!local_endpoint(
            LlmProviderId::Gemini,
            Some("http://localhost")
        ));
        assert!(local_endpoint(LlmProviderId::Ollama, None));
    }

    #[test]
    fn inactive_or_placeholder_local_routes_never_get_prompts() {
        let defaults = crate::config::settings::AppSettings::default().routes;
        let mut all_off = defaults.clone();
        for r in &mut all_off {
            r.enabled = false;
        }
        // No route active and no key: nothing may run (before, every route was tried,
        // including the Custom placeholder https://api.example.com/v1).
        assert!(select_candidate_routes_with(&all_off, |_| false).is_empty());
        assert!(select_candidate_routes_with(&all_off, |_| true).is_empty());

        // An active Custom route with the placeholder or an empty URL is skipped.
        let routes = vec![
            route(
                LlmProviderId::Custom,
                Some("https://api.example.com/v1"),
                true,
            ),
            route(LlmProviderId::Custom, Some("  "), true),
            route(LlmProviderId::Custom, None, true),
            route(LlmProviderId::Gemini, None, true),
        ];
        let picked = select_candidate_routes_with(&routes, |_| true);
        assert_eq!(picked.len(), 1);
        assert_eq!(picked[0].provider, LlmProviderId::Gemini);

        // A real Custom URL and an active Ollama route run without a key.
        let routes = vec![
            route(LlmProviderId::Custom, Some("https://llm.internal/v1"), true),
            route(LlmProviderId::Ollama, Some("http://127.0.0.1:11434"), true),
        ];
        assert_eq!(select_candidate_routes_with(&routes, |_| false).len(), 2);
    }

    #[test]
    fn readiness_error_allows_ollama_without_key() {
        let routes = vec![ProviderRoute {
            provider: LlmProviderId::Ollama,
            model: "qwen2.5-coder:7b".to_string(),
            base_url: Some("http://127.0.0.1:11434".to_string()),
            enabled: true,
            advanced: CustomAdvanced::default(),
        }];
        assert_eq!(ai_routes_readiness_error_with(&routes, |_| false), None);
    }

    #[test]
    fn readiness_ignores_disabled_cloud_routes() {
        let routes = vec![
            ProviderRoute {
                provider: LlmProviderId::Gemini,
                model: "gemini-2.5-flash".to_string(),
                base_url: None,
                enabled: false,
                advanced: CustomAdvanced::default(),
            },
            ProviderRoute {
                provider: LlmProviderId::Groq,
                model: "llama-3.3-70b-versatile".to_string(),
                base_url: None,
                enabled: true,
                advanced: CustomAdvanced::default(),
            },
        ];
        assert!(ai_routes_readiness_error_with(&routes, |p| p == LlmProviderId::Gemini).is_some());
    }

    #[test]
    fn missing_model_and_invalid_endpoints_do_not_receive_requests() {
        let mut missing = route(LlmProviderId::Gemini, None, true);
        missing.model = " ".to_string();
        for (candidate, guidance) in [
            (missing, "model name"),
            (
                route(LlmProviderId::Ollama, Some("bad-address"), true),
                "Base URL",
            ),
            (
                route(
                    LlmProviderId::Custom,
                    Some("https://API.EXAMPLE.COM/v1/"),
                    true,
                ),
                "Base URL",
            ),
        ] {
            let routes = [candidate];
            assert!(select_candidate_routes_with(&routes, |_| true).is_empty());
            assert!(
                ai_routes_readiness_error_with(&routes, |_| true)
                    .unwrap()
                    .contains(guidance)
            );
        }
    }

    #[test]
    fn readiness_error_flags_placeholder_custom_route() {
        let routes = vec![ProviderRoute {
            provider: LlmProviderId::Custom,
            model: "llama-3.3-70b-instruct".to_string(),
            base_url: Some("https://api.example.com/v1".to_string()),
            enabled: true,
            advanced: CustomAdvanced::default(),
        }];
        let err = ai_routes_readiness_error_with(&routes, |_| false)
            .expect("missing endpoint/key should fail");
        assert!(err.contains("Custom"));

        // Storing a custom key while leaving placeholder URL should still be flagged.
        let err_with_key = ai_routes_readiness_error_with(&routes, |p| p == LlmProviderId::Custom)
            .expect("placeholder custom URL should fail even with key");
        assert!(err_with_key.contains("Custom"));
    }

    #[test]
    fn disabling_all_routes_disables_inference() {
        let routes = vec![ProviderRoute {
            provider: LlmProviderId::Gemini,
            model: "gemini-2.5-flash".to_string(),
            base_url: None,
            enabled: false,
            advanced: CustomAdvanced::default(),
        }];
        let picked = select_candidate_routes_with(&routes, |p| p == LlmProviderId::Gemini);
        assert!(picked.is_empty());
    }

    #[test]
    fn custom_route_with_no_key_header_is_ready_without_a_stored_key() {
        let mut custom = route(LlmProviderId::Custom, Some("https://llm.internal/v1"), true);
        custom.advanced.key_header = CustomKeyHeader::NoKey;
        let routes = vec![custom.clone()];
        assert_eq!(ai_routes_readiness_error_with(&routes, |_| false), None);
        let picked = select_candidate_routes_with(&routes, |_| false);
        assert_eq!(picked.len(), 1);
        assert_eq!(picked[0].advanced.key_header, CustomKeyHeader::NoKey);
        // The placeholder URL is still not ready, whatever the key header is.
        custom.base_url = Some("https://api.example.com/v1".to_string());
        assert!(ai_routes_readiness_error_with(&[custom], |_| false).is_some());
    }
}
