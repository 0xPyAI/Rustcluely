use crate::config::settings::SttEngineMode;
use reqwest::multipart;
use serde::Deserialize;

/// Encodes 16kHz mono float PCM into an in-memory standard RIFF/WAV byte buffer.
pub fn encode_pcm16_wav(samples: &[f32], sample_rate: u32) -> Vec<u8> {
    let data_len = (samples.len() * 2) as u32;
    let riff_len = 36 + data_len;
    let byte_rate = sample_rate * 2;
    let mut wav = Vec::with_capacity(44 + data_len as usize);

    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&riff_len.to_le_bytes());
    wav.extend_from_slice(b"WAVE");
    wav.extend_from_slice(b"fmt ");
    wav.extend_from_slice(&16u32.to_le_bytes()); // PCM chunk size
    wav.extend_from_slice(&1u16.to_le_bytes()); // PCM linear format
    wav.extend_from_slice(&1u16.to_le_bytes()); // mono
    wav.extend_from_slice(&sample_rate.to_le_bytes());
    wav.extend_from_slice(&byte_rate.to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes()); // block align
    wav.extend_from_slice(&16u16.to_le_bytes()); // bits per sample
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_len.to_le_bytes());

    for &sample in samples {
        let clamped = (sample.clamp(-1.0, 1.0) * 32767.0).round() as i16;
        wav.extend_from_slice(&clamped.to_le_bytes());
    }
    wav
}

#[derive(Deserialize)]
struct OpenAiSttResponse {
    text: Option<String>,
}

#[derive(Deserialize)]
struct DeepgramResponse {
    results: Option<DeepgramResults>,
}

#[derive(Deserialize)]
struct DeepgramResults {
    channels: Vec<DeepgramChannel>,
}

#[derive(Deserialize)]
struct DeepgramChannel {
    alternatives: Vec<DeepgramAlternative>,
}

#[derive(Deserialize)]
struct DeepgramAlternative {
    transcript: Option<String>,
}

#[derive(Deserialize)]
struct AzureSttResponse {
    #[serde(rename = "DisplayText")]
    display_text: Option<String>,
}

/// True only for plain lowercase ASCII letters and digits, 2 to 40 characters long.
/// Real Azure Speech regions (`eastus`, `southeastasia`, `westus3`, ...) match this, and no
/// dots, hyphens, `@`, slashes, or query characters can change the URL authority.
pub(crate) fn is_valid_azure_region(region: &str) -> bool {
    region.len() >= 2
        && region.len() <= 40
        && region
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
}

fn azure_stt_url(region: &str, lang: &str) -> Result<reqwest::Url, String> {
    if !is_valid_azure_region(region) {
        return Err(
            "Invalid Azure region (expected lowercase letters/digits such as eastus).".into(),
        );
    }
    let mut url = reqwest::Url::parse(&format!(
        "https://{region}.stt.speech.microsoft.com/speech/recognition/conversation/cognitiveservices/v1"
    ))
    .map_err(|_| "Invalid Azure region (expected lowercase letters/digits such as eastus).".to_string())?;
    url.query_pairs_mut().append_pair("language", lang);
    let expected_host = format!("{region}.stt.speech.microsoft.com");
    if url.host_str() != Some(expected_host.as_str()) {
        return Err(
            "Invalid Azure region (expected lowercase letters/digits such as eastus).".to_string(),
        );
    }
    Ok(url)
}

fn deepgram_url(lang_param: &str) -> reqwest::Url {
    let mut url = reqwest::Url::parse("https://api.deepgram.com/v1/listen")
        .expect("static Deepgram URL must parse");
    url.query_pairs_mut()
        .append_pair("model", "nova-3")
        .append_pair("smart_format", "true")
        .append_pair("language", lang_param);
    url
}

async fn http_error_message(label: &str, mut res: reqwest::Response) -> String {
    let status = res.status();
    let read_body = async {
        let mut bytes = Vec::new();
        let mut remaining = 2048usize;
        while remaining > 0 {
            match res.chunk().await {
                Ok(Some(chunk)) => {
                    let take = chunk.len().min(remaining);
                    bytes.extend_from_slice(&chunk[..take]);
                    remaining -= take;
                }
                _ => break,
            }
        }
        bytes
    };
    let bytes = tokio::time::timeout(std::time::Duration::from_secs(5), read_body)
        .await
        .unwrap_or_default();
    let text = String::from_utf8_lossy(&bytes);
    let redacted = crate::config::secrets::redact_sensitive_tokens(&text);
    let snippet: String = redacted.trim().chars().take(200).collect();
    if snippet.is_empty() {
        format!("{label} HTTP {status}")
    } else {
        format!("{label} HTTP {status}: {snippet}")
    }
}

/// Optional cloud STT fallback when local Whisper is disabled or bypassed.
pub async fn transcribe_cloud(
    client: &reqwest::Client,
    engine: SttEngineMode,
    api_key: &str,
    azure_region: Option<&str>,
    language: &str,
    samples_16khz: &[f32],
) -> Result<String, String> {
    if samples_16khz.is_empty() {
        return Ok(String::new());
    }
    let wav = encode_pcm16_wav(samples_16khz, 16_000);

    match engine {
        SttEngineMode::GroqWhisper => {
            let file_part = multipart::Part::bytes(wav)
                .file_name("turn.wav")
                .mime_str("audio/wav")
                .map_err(|e| e.to_string())?;
            let mut form = multipart::Form::new()
                .text("model", "whisper-large-v3-turbo")
                .part("file", file_part);
            if !language.is_empty() && language != "auto" {
                form = form.text("language", language.to_string());
            }
            let res = client
                .post("https://api.groq.com/openai/v1/audio/transcriptions")
                .bearer_auth(api_key)
                .multipart(form)
                .send()
                .await
                .map_err(|e| format!("Groq Whisper request error: {e}"))?;
            if !res.status().is_success() {
                return Err(http_error_message("Groq Whisper", res).await);
            }
            let body: OpenAiSttResponse = res.json().await.map_err(|e| e.to_string())?;
            Ok(body.text.unwrap_or_default().trim().to_string())
        }
        SttEngineMode::Deepgram => {
            let lang_param = if language.is_empty() || language == "auto" {
                "en"
            } else {
                language
            };
            let url = deepgram_url(lang_param);
            let mut token_header = String::with_capacity(6 + api_key.len());
            token_header.push_str("Token ");
            token_header.push_str(api_key);
            let header_result = reqwest::header::HeaderValue::from_str(&token_header);
            crate::config::secrets::zeroize_string(&mut token_header);
            let mut hv =
                header_result.map_err(|_| "Invalid characters in Deepgram key".to_string())?;
            hv.set_sensitive(true);
            let res = client
                .post(url)
                .header(reqwest::header::AUTHORIZATION, hv)
                .header("Content-Type", "audio/wav")
                .body(wav)
                .send()
                .await
                .map_err(|e| format!("Deepgram request error: {e}"))?;
            if !res.status().is_success() {
                return Err(http_error_message("Deepgram", res).await);
            }
            let body: DeepgramResponse = res.json().await.map_err(|e| e.to_string())?;
            Ok(body
                .results
                .and_then(|r| r.channels.into_iter().next())
                .and_then(|c| c.alternatives.into_iter().next())
                .and_then(|a| a.transcript)
                .unwrap_or_default()
                .trim()
                .to_string())
        }
        SttEngineMode::AzureRest => {
            let lang = if language.is_empty() || language == "auto" || language == "en" {
                "en-US"
            } else {
                language
            };
            let url = azure_stt_url(azure_region.unwrap_or(""), lang)?;
            let mut key_hv = reqwest::header::HeaderValue::from_str(api_key)
                .map_err(|_| "Invalid characters in Azure key".to_string())?;
            key_hv.set_sensitive(true);
            let res = client
                .post(url)
                .header("Ocp-Apim-Subscription-Key", key_hv)
                .header(
                    "Content-Type",
                    "audio/wav; codecs=audio/pcm; samplerate=16000",
                )
                .body(wav)
                .send()
                .await
                .map_err(|e| format!("Azure Speech request error: {e}"))?;
            if !res.status().is_success() {
                return Err(http_error_message("Azure Speech", res).await);
            }
            let body: AzureSttResponse = res.json().await.map_err(|e| e.to_string())?;
            Ok(body.display_text.unwrap_or_default().trim().to_string())
        }
        SttEngineMode::LocalWhisper => Err("local whisper selected".to_string()),
        SttEngineMode::GeminiLive => {
            Err("Gemini Live streams audio and does not upload turns".to_string())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encode_pcm16_wav_writes_valid_riff_header_and_length() {
        let wav = encode_pcm16_wav(&[0.0, 0.5, -0.5, 1.0], 16_000);
        assert_eq!(&wav[0..4], b"RIFF");
        assert_eq!(&wav[8..12], b"WAVE");
        assert_eq!(wav.len(), 44 + 8);
    }

    #[test]
    fn azure_region_accepts_only_lowercase_alphanumeric_ids() {
        assert!(is_valid_azure_region("eastus"));
        assert!(is_valid_azure_region("southeastasia"));
        assert!(is_valid_azure_region("westus3"));
        assert!(is_valid_azure_region("brazilsouth"));
        assert!(!is_valid_azure_region("x@evil.com/path?"));
        assert!(!is_valid_azure_region("evil.com"));
        assert!(!is_valid_azure_region(""));
        assert!(!is_valid_azure_region("a"));
        assert!(!is_valid_azure_region("EASTUS"));
        assert!(!is_valid_azure_region("east-us"));
        assert!(!is_valid_azure_region("-eastus"));
        assert!(!is_valid_azure_region(&"a".repeat(41)));
    }

    #[test]
    fn azure_url_keeps_host_and_encodes_language_query() {
        let url = azure_stt_url("eastus", "en&model=evil").unwrap();
        assert_eq!(url.host_str(), Some("eastus.stt.speech.microsoft.com"));
        let pairs: Vec<_> = url.query_pairs().into_owned().collect();
        assert_eq!(
            pairs,
            vec![("language".to_string(), "en&model=evil".to_string())]
        );
        assert_eq!(url.query(), Some("language=en%26model%3Devil"));

        for bad in ["x@evil.com/path?", "evil.com", "", "EASTUS", "east-us"] {
            let err = azure_stt_url(bad, "en-US").unwrap_err();
            assert_eq!(
                err,
                "Invalid Azure region (expected lowercase letters/digits such as eastus)."
            );
        }
    }

    #[test]
    fn deepgram_url_keeps_host_and_encodes_query_params() {
        let url = deepgram_url("en&model=evil");
        assert_eq!(url.host_str(), Some("api.deepgram.com"));
        assert_eq!(url.path(), "/v1/listen");
        let pairs: Vec<_> = url.query_pairs().into_owned().collect();
        assert_eq!(
            pairs,
            vec![
                ("model".to_string(), "nova-3".to_string()),
                ("smart_format".to_string(), "true".to_string()),
                ("language".to_string(), "en&model=evil".to_string()),
            ]
        );
    }
}
