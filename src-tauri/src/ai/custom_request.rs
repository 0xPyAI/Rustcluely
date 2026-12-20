//! Advanced settings of the Custom route (Settings -> AI Models -> Custom -> Advanced): the
//! tool name (the `User-Agent` header), the header that carries the API key, extra headers,
//! extra body fields and the response wait. They change only the chat, model-list and key-check
//! requests to the Custom Base URL; other providers never use them. Errors name a header, but
//! never contain a header value, the tool name or the body.

use crate::ai::providers::{STREAM_CONNECT_TIMEOUT, STREAM_READ_TIMEOUT};
use crate::config::settings::{CustomAdvanced, CustomKeyHeader, LlmProviderId, ProviderRoute};
use reqwest::RequestBuilder;
use reqwest::header::{AUTHORIZATION, HeaderName, HeaderValue, USER_AGENT};
use serde_json::{Map, Value};
use std::sync::Mutex;
use std::time::Duration;

pub const MAX_EXTRA_HEADERS: usize = 20;
pub const MAX_HEADER_VALUE_CHARS: usize = 4096;
pub const MAX_EXTRA_BODY_BYTES: usize = 16 * 1024;
pub const MIN_TIMEOUT_SECS: u32 = 5;
pub const MAX_TIMEOUT_SECS: u32 = 600;

/// Headers that the HTTP client or the app sets. A second value would break the request.
const RESERVED_HEADERS: [&str; 5] = [
    "host",
    "content-length",
    "transfer-encoding",
    "connection",
    "content-type",
];
/// Chat fields that the app sets.
const RESERVED_BODY_KEYS: [&str; 3] = ["model", "messages", "stream"];

fn advanced_error(message: impl std::fmt::Display) -> String {
    format!("Custom route, Advanced: {message}")
}

/// A header name for a message: printable, and at most 64 characters.
fn shown(name: &str) -> String {
    let mut text: String = name.chars().take(64).collect();
    if name.chars().count() > 64 {
        text.push_str("...");
    }
    text.escape_debug().to_string()
}

enum KeyHeader {
    Bearer,
    Named(HeaderName),
    NoKey,
}

/// Advanced settings that passed `check`, ready to go on a request.
pub struct CheckedAdvanced {
    user_agent: Option<HeaderValue>,
    key_header: KeyHeader,
    headers: Vec<(HeaderName, HeaderValue)>,
    body: Option<Map<String, Value>>,
    timeout: Option<Duration>,
}

/// Checks the Advanced settings of the Custom route. The error tells the user what to change.
pub fn check(advanced: &CustomAdvanced) -> Result<CheckedAdvanced, String> {
    let user_agent = tool_name(&advanced.user_agent)?;
    let key_header = match advanced.key_header {
        CustomKeyHeader::Bearer => KeyHeader::Bearer,
        CustomKeyHeader::NoKey => KeyHeader::NoKey,
        CustomKeyHeader::Header => {
            let name = advanced.key_header_name.trim();
            if name.is_empty() {
                return Err(advanced_error(
                    "enter the name of the key header, or choose another key header.",
                ));
            }
            let parsed = header_name(name)?;
            if parsed == USER_AGENT {
                return Err(advanced_error(
                    "the key cannot go in `User-Agent`. Choose another key header name.",
                ));
            }
            KeyHeader::Named(parsed)
        }
    };
    let active_key_header = match &key_header {
        KeyHeader::Bearer => Some(AUTHORIZATION),
        KeyHeader::Named(name) => Some(name.clone()),
        KeyHeader::NoKey => None,
    };

    if advanced.extra_headers.len() > MAX_EXTRA_HEADERS {
        return Err(advanced_error(format!(
            "use at most {MAX_EXTRA_HEADERS} extra headers."
        )));
    }
    let mut headers: Vec<(HeaderName, HeaderValue)> = Vec::new();
    for (index, header) in advanced.extra_headers.iter().enumerate() {
        let name = header.name.trim();
        if name.is_empty() {
            return Err(advanced_error(format!(
                "extra header {} has no name. Enter a name or remove the row.",
                index + 1
            )));
        }
        let parsed = header_name(name)?;
        if parsed == USER_AGENT {
            return Err(advanced_error(format!(
                "`{}` cannot be an extra header. Use the Tool name field.",
                shown(name)
            )));
        }
        if active_key_header.as_ref() == Some(&parsed) {
            return Err(advanced_error(format!(
                "`{}` is the key header. Remove it from the extra headers or choose another key header.",
                shown(name)
            )));
        }
        if headers.iter().any(|(existing, _)| *existing == parsed) {
            return Err(advanced_error(format!(
                "`{}` is in the extra headers more than once.",
                shown(name)
            )));
        }
        let value = header.value.trim();
        if value.chars().count() > MAX_HEADER_VALUE_CHARS {
            return Err(advanced_error(format!(
                "the value of `{}` is longer than {MAX_HEADER_VALUE_CHARS} characters.",
                shown(name)
            )));
        }
        let mut parsed_value = HeaderValue::from_str(value).map_err(|_| {
            advanced_error(format!(
                "the value of `{}` has a character that a header cannot have, for example a line break.",
                shown(name)
            ))
        })?;
        parsed_value.set_sensitive(true);
        headers.push((parsed, parsed_value));
    }

    let body = extra_body(&advanced.extra_body)?;
    let timeout = match advanced.timeout_secs {
        None => None,
        Some(secs) if (MIN_TIMEOUT_SECS..=MAX_TIMEOUT_SECS).contains(&secs) => {
            Some(Duration::from_secs(secs.into()))
        }
        Some(_) => {
            return Err(advanced_error(format!(
                "the response wait must be {MIN_TIMEOUT_SECS} to {MAX_TIMEOUT_SECS} seconds, or empty for the default."
            )));
        }
    };
    Ok(CheckedAdvanced {
        user_agent,
        key_header,
        headers,
        body,
        timeout,
    })
}

/// The tool name for the `User-Agent` header, trimmed. Empty sends no `User-Agent`.
fn tool_name(text: &str) -> Result<Option<HeaderValue>, String> {
    let name = text.trim();
    if name.is_empty() {
        return Ok(None);
    }
    if name.chars().count() > MAX_HEADER_VALUE_CHARS {
        return Err(advanced_error(format!(
            "the tool name is longer than {MAX_HEADER_VALUE_CHARS} characters."
        )));
    }
    let mut value = HeaderValue::from_str(name).map_err(|_| {
        advanced_error(
            "the tool name has a character that a header cannot have, for example a line break.",
        )
    })?;
    value.set_sensitive(true);
    Ok(Some(value))
}

/// Checks the Advanced settings of the Custom routes, before the settings are saved.
pub fn check_routes(routes: &[ProviderRoute]) -> Result<(), String> {
    for route in routes
        .iter()
        .filter(|r| r.provider == LlmProviderId::Custom)
    {
        check(&route.advanced)?;
    }
    Ok(())
}

/// The Advanced settings for a request of `provider`. Only the Custom route has them; for the
/// other providers they are not even checked.
pub fn for_provider(
    provider: LlmProviderId,
    advanced: &CustomAdvanced,
) -> Result<Option<CheckedAdvanced>, String> {
    if provider == LlmProviderId::Custom {
        check(advanced).map(Some)
    } else {
        Ok(None)
    }
}

fn header_name(name: &str) -> Result<HeaderName, String> {
    let parsed = HeaderName::from_bytes(name.as_bytes())
        .map_err(|_| advanced_error(format!("`{}` is not a valid header name.", shown(name))))?;
    if RESERVED_HEADERS.contains(&parsed.as_str()) {
        return Err(advanced_error(format!(
            "`{}` is set by the app and cannot be changed here.",
            shown(name)
        )));
    }
    Ok(parsed)
}

fn extra_body(text: &str) -> Result<Option<Map<String, Value>>, String> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    if text.len() > MAX_EXTRA_BODY_BYTES {
        return Err(advanced_error("the extra body is larger than 16 KB."));
    }
    let value: Value = serde_json::from_str(text)
        .map_err(|e| advanced_error(format!("the extra body is not valid JSON ({e}).")))?;
    let Value::Object(fields) = value else {
        return Err(advanced_error(
            "the extra body must be a JSON object, in braces { }.",
        ));
    };
    if let Some(key) = RESERVED_BODY_KEYS
        .iter()
        .find(|key| fields.contains_key(**key))
    {
        return Err(advanced_error(format!(
            "the extra body cannot set `{key}`, because the app sets it."
        )));
    }
    Ok(Some(fields))
}

impl CheckedAdvanced {
    /// Adds the tool name (when one is set), the key header (when there is a key and the mode
    /// sends one) and the extra headers.
    pub fn apply_headers(
        &self,
        mut builder: RequestBuilder,
        api_key: Option<&str>,
    ) -> Result<RequestBuilder, String> {
        if let Some(agent) = &self.user_agent {
            builder = builder.header(USER_AGENT, agent.clone());
        }
        if let Some(key) = api_key.map(str::trim).filter(|k| !k.is_empty()) {
            match &self.key_header {
                KeyHeader::Bearer => {
                    let value =
                        crate::config::secrets::bearer_header_value(key).ok_or_else(|| {
                            advanced_error("the API key has a character that a header cannot have.")
                        })?;
                    builder = builder.header(AUTHORIZATION, value);
                }
                KeyHeader::Named(name) => {
                    let value =
                        crate::config::secrets::sensitive_header_value(key).ok_or_else(|| {
                            advanced_error("the API key has a character that a header cannot have.")
                        })?;
                    builder = builder.header(name.clone(), value);
                }
                KeyHeader::NoKey => {}
            }
        }
        for (name, value) in &self.headers {
            builder = builder.header(name.clone(), value.clone());
        }
        Ok(builder)
    }

    /// Puts the extra body fields at the top level of a chat payload.
    pub fn merge_body(&self, payload: &mut Value) {
        if let (Some(fields), Some(target)) = (&self.body, payload.as_object_mut()) {
            for (key, value) in fields {
                target.insert(key.clone(), value.clone());
            }
        }
    }

    /// The response wait. Chat uses it as the time until the answer starts; the model list and
    /// the key check use it as the time for the whole request.
    pub fn timeout(&self) -> Option<Duration> {
        self.timeout
    }
}

fn zeroize_json_value(value: &mut Value) {
    match value {
        Value::String(text) => crate::config::secrets::zeroize_string(text),
        Value::Array(items) => {
            for item in items {
                zeroize_json_value(item);
            }
        }
        Value::Object(map) => {
            let entries = std::mem::take(map);
            for (mut key, mut item) in entries {
                crate::config::secrets::zeroize_string(&mut key);
                zeroize_json_value(&mut item);
            }
        }
        _ => {}
    }
}

/// Clears the cloned extra-body fields when the checked request options are
/// dropped. Header values are owned by the HTTP client types and cannot be
/// cleared through their safe API; they stay flagged sensitive.
impl Drop for CheckedAdvanced {
    fn drop(&mut self) {
        if let Some(body) = self.body.take() {
            for (mut key, mut value) in body {
                crate::config::secrets::zeroize_string(&mut key);
                zeroize_json_value(&mut value);
            }
        }
    }
}

/// A streaming client for Custom chat requests with a response wait. The default stream client
/// stops a request after 120 s without data, also before the answer starts, so a longer wait
/// needs a longer read timeout. The read timeout is never shorter than the default one, and
/// there is no total timeout, so a long answer is never cut.
pub fn waiting_client(wait: Duration, local: bool) -> Result<reqwest::Client, String> {
    if local {
        return crate::pipeline::local_client(waiting_read_timeout(wait));
    }
    static CLIENT: Mutex<Option<(Duration, reqwest::Client)>> = Mutex::new(None);
    let mut cached = CLIENT
        .lock()
        .map_err(|_| "HTTP client cache lock poisoned".to_string())?;
    if let Some((cached_wait, client)) = cached.as_ref()
        && *cached_wait == wait
    {
        return Ok(client.clone());
    }
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(STREAM_CONNECT_TIMEOUT)
        .read_timeout(waiting_read_timeout(wait))
        .build()
        .map_err(|e| format!("failed building the HTTP client: {e}"))?;
    *cached = Some((wait, client.clone()));
    Ok(client)
}

/// Read timeout of the waiting client: the default, or a little more than a longer wait, so
/// that the wait (with its clear message) always ends first.
fn waiting_read_timeout(wait: Duration) -> Duration {
    if wait < STREAM_READ_TIMEOUT {
        STREAM_READ_TIMEOUT
    } else {
        wait + Duration::from_secs(1)
    }
}

/// Sends a chat request. With a wait, the answer must start (the response headers must
/// arrive) within it. The caller reads the body after this returns, so the wait never cuts a
/// long answer.
pub async fn send_with_start_wait(
    builder: RequestBuilder,
    wait: Option<Duration>,
    provider_label: &str,
) -> Result<reqwest::Response, String> {
    let sent = match wait {
        Some(wait) => tokio::time::timeout(wait, builder.send())
            .await
            .map_err(|_| no_reply_error(wait))?,
        None => builder.send().await,
    };
    sent.map_err(|e| format!("{provider_label} connection error: {e}"))
}

/// Error when the Custom endpoint did not answer within the response wait.
pub fn no_reply_error(wait: Duration) -> String {
    format!(
        "No answer from the Custom endpoint within {} s (Response wait in the Custom route Advanced settings)",
        wait.as_secs_f32()
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::settings::CustomHeader;

    fn header(name: &str, value: &str) -> CustomHeader {
        CustomHeader {
            name: name.to_string(),
            value: value.to_string(),
        }
    }

    fn with_headers(headers: Vec<CustomHeader>) -> CustomAdvanced {
        CustomAdvanced {
            extra_headers: headers,
            ..Default::default()
        }
    }

    fn check_err(advanced: &CustomAdvanced) -> String {
        match check(advanced) {
            Ok(_) => panic!("{advanced:?} must be refused"),
            Err(err) => err,
        }
    }

    /// Builds a GET request with the Advanced settings, without sending it.
    fn built(advanced: &CustomAdvanced, key: Option<&str>) -> reqwest::Request {
        let client = reqwest::Client::new();
        check(advanced)
            .unwrap()
            .apply_headers(client.get("https://llm.internal/v1/models"), key)
            .unwrap()
            .build()
            .unwrap()
    }

    #[test]
    fn bearer_mode_sends_the_key_as_before() {
        let request = built(&CustomAdvanced::default(), Some("key-123"));
        assert_eq!(request.headers()["authorization"], "Bearer key-123");
        assert!(request.headers()["authorization"].is_sensitive());
        // No key: no header, as before.
        assert!(
            built(&CustomAdvanced::default(), None)
                .headers()
                .get("authorization")
                .is_none()
        );
    }

    #[test]
    fn header_mode_sends_the_key_in_the_named_header() {
        let advanced = CustomAdvanced {
            key_header: CustomKeyHeader::Header,
            key_header_name: " Key-Name ".to_string(),
            ..Default::default()
        };
        let request = built(&advanced, Some("key-123"));
        assert_eq!(request.headers()["key-name"], "key-123");
        assert!(request.headers()["key-name"].is_sensitive());
        assert!(request.headers().get("authorization").is_none());

        // The raw key may also go in Authorization, without "Bearer".
        let raw = CustomAdvanced {
            key_header: CustomKeyHeader::Header,
            key_header_name: "Authorization".to_string(),
            ..Default::default()
        };
        assert_eq!(
            built(&raw, Some("key-123")).headers()["authorization"],
            "key-123"
        );
    }

    #[test]
    fn none_mode_never_sends_the_key() {
        let advanced = CustomAdvanced {
            key_header: CustomKeyHeader::NoKey,
            ..Default::default()
        };
        let request = built(&advanced, Some("key-123"));
        assert!(request.headers().get("authorization").is_none());
        assert!(
            request
                .headers()
                .values()
                .all(|v| v.to_str().is_ok_and(|v| !v.contains("key-123")))
        );
    }

    #[test]
    fn invalid_key_characters_return_an_error_instead_of_panicking() {
        let client = reqwest::Client::new();
        let bearer = check(&CustomAdvanced::default()).unwrap().apply_headers(
            client.get("https://llm.internal/v1/models"),
            Some("bad\r\nkey"),
        );
        assert!(bearer.unwrap_err().contains("header"));
        let named = CustomAdvanced {
            key_header: CustomKeyHeader::Header,
            key_header_name: "X-Key".to_string(),
            ..Default::default()
        };
        let named = check(&named).unwrap().apply_headers(
            client.get("https://llm.internal/v1/models"),
            Some("bad\r\nkey"),
        );
        assert!(named.unwrap_err().contains("header"));
    }

    #[test]
    fn zeroize_json_value_clears_nested_strings() {
        let mut value = serde_json::json!(["secret-item", { "token": "secret-token" }, 7]);
        zeroize_json_value(&mut value);
        assert!(!value.to_string().contains("secret"));
        assert_eq!(value[0], "");
        assert_eq!(value[1], serde_json::json!({}));
        assert_eq!(value[2], 7);
    }

    #[test]
    fn header_mode_needs_a_valid_name() {
        for name in ["", "  ", "Bad Name", "Host", "content-type"] {
            let advanced = CustomAdvanced {
                key_header: CustomKeyHeader::Header,
                key_header_name: name.to_string(),
                ..Default::default()
            };
            assert!(check_err(&advanced).starts_with("Custom route, Advanced:"));
        }
    }

    #[test]
    fn extra_headers_go_on_the_request() {
        let advanced = with_headers(vec![header("X-Name", " value ")]);
        let request = built(&advanced, Some("key-123"));
        assert_eq!(request.headers()["x-name"], "value");
        assert!(request.headers()["x-name"].is_sensitive());
        assert_eq!(request.headers()["authorization"], "Bearer key-123");
    }

    fn with_tool_name(name: &str) -> CustomAdvanced {
        CustomAdvanced {
            user_agent: name.to_string(),
            ..Default::default()
        }
    }

    #[test]
    fn the_tool_name_goes_in_user_agent_and_an_empty_one_sends_none() {
        let request = built(&with_tool_name(" my-app/1.0 "), Some("key-123"));
        let agents: Vec<_> = request.headers().get_all("user-agent").iter().collect();
        assert_eq!(agents, ["my-app/1.0"], "exactly one User-Agent");
        assert!(request.headers()["user-agent"].is_sensitive());
        assert_eq!(request.headers()["authorization"], "Bearer key-123");
        for empty in ["", "   "] {
            let request = built(&with_tool_name(empty), Some("key-123"));
            assert!(request.headers().get("user-agent").is_none(), "{empty:?}");
        }
        // The tool name goes on requests without a key too.
        let no_key = CustomAdvanced {
            key_header: CustomKeyHeader::NoKey,
            ..with_tool_name("my-app/1.0")
        };
        assert_eq!(built(&no_key, None).headers()["user-agent"], "my-app/1.0");
    }

    #[test]
    fn the_tool_name_must_be_a_valid_header_value() {
        for bad in ["my-app\r\nX-Other: b", "my-app\nb", "my-app\u{7f}"] {
            let err = check_err(&with_tool_name(bad));
            assert!(err.contains("tool name has a character"), "{err}");
            assert!(
                !err.contains("my-app"),
                "the name never goes in errors: {err}"
            );
        }
        let err = check_err(&with_tool_name(&"v".repeat(MAX_HEADER_VALUE_CHARS + 1)));
        assert!(err.contains("tool name is longer than 4096"), "{err}");
        // The limit itself, a tab and characters beyond ASCII are fine, as for other values.
        for ok in [
            "v".repeat(MAX_HEADER_VALUE_CHARS),
            "my\tapp".to_string(),
            "app \u{e9}".to_string(),
        ] {
            assert!(check(&with_tool_name(&ok)).is_ok(), "{ok:?}");
        }
    }

    #[test]
    fn user_agent_is_refused_as_an_extra_header_and_as_the_key_header() {
        for name in ["User-Agent", "user-agent", " USER-AGENT "] {
            let err = check_err(&with_headers(vec![header(name, "my-app/1.0")]));
            assert!(err.contains("Use the Tool name field."), "{err}");
            assert!(!err.contains("my-app"), "{err}");
        }
        let key_in_agent = CustomAdvanced {
            key_header: CustomKeyHeader::Header,
            key_header_name: "User-Agent".to_string(),
            ..Default::default()
        };
        assert!(check_err(&key_in_agent).contains("the key cannot go in `User-Agent`"));
    }

    #[test]
    fn header_checks_refuse_bad_rows() {
        let cases: Vec<(CustomAdvanced, &str)> = vec![
            (with_headers(vec![header("", "value")]), "has no name"),
            (
                with_headers(vec![header("Bad Name", "v")]),
                "not a valid header name",
            ),
            (
                with_headers(vec![header("X-Bad:", "v")]),
                "not a valid header name",
            ),
            (
                with_headers(vec![header("X-Name", "a\r\nX-Other: b")]),
                "line break",
            ),
            (with_headers(vec![header("X-Name", "a\nb")]), "line break"),
            (
                with_headers(vec![header("X-Name", "a\u{7f}")]),
                "line break",
            ),
            (
                with_headers(vec![header("X-Name", "1"), header("x-name", "2")]),
                "more than once",
            ),
            (
                with_headers(vec![header("Authorization", "v")]),
                "is the key header",
            ),
            (
                with_headers(vec![header("x", &"v".repeat(MAX_HEADER_VALUE_CHARS + 1))]),
                "longer than 4096",
            ),
            (
                with_headers(
                    (0..=MAX_EXTRA_HEADERS)
                        .map(|i| header(&format!("X-H{i}"), "v"))
                        .collect(),
                ),
                "at most 20",
            ),
        ];
        for (advanced, expected) in cases {
            let err = check_err(&advanced);
            assert!(err.contains(expected), "{err}");
            assert!(!err.contains("X-Other"), "values never go in errors: {err}");
        }
        for reserved in [
            "Host",
            "Content-Length",
            "Transfer-Encoding",
            "Connection",
            "Content-Type",
        ] {
            let err = check_err(&with_headers(vec![header(reserved, "v")]));
            assert!(err.contains("set by the app"), "{err}");
        }
    }

    #[test]
    fn header_limits_are_inclusive() {
        let full = with_headers(
            (0..MAX_EXTRA_HEADERS)
                .map(|i| header(&format!("X-H{i}"), "v"))
                .collect(),
        );
        assert!(check(&full).is_ok());
        let long = with_headers(vec![header("X-Long", &"v".repeat(MAX_HEADER_VALUE_CHARS))]);
        assert!(check(&long).is_ok());
        assert!(check(&with_headers(vec![header("X-Empty", "")])).is_ok());
    }

    #[test]
    fn the_key_header_is_refused_as_an_extra_header_only_when_it_is_active() {
        let named = CustomAdvanced {
            key_header: CustomKeyHeader::Header,
            key_header_name: "Key-Name".to_string(),
            extra_headers: vec![header("KEY-NAME", "v")],
            ..Default::default()
        };
        assert!(check_err(&named).contains("is the key header"));
        // With another key header, Authorization is a normal extra header.
        let mut other = named.clone();
        other.extra_headers = vec![header("Authorization", "Basic abc")];
        assert!(check(&other).is_ok());
        let none = CustomAdvanced {
            key_header: CustomKeyHeader::NoKey,
            extra_headers: vec![header("Authorization", "Basic abc")],
            ..Default::default()
        };
        assert_eq!(
            built(&none, Some("key-123")).headers()["authorization"],
            "Basic abc"
        );
    }

    fn with_body(body: &str) -> CustomAdvanced {
        CustomAdvanced {
            extra_body: body.to_string(),
            ..Default::default()
        }
    }

    #[test]
    fn extra_body_merges_at_the_top_level() {
        let checked = check(&with_body(
            r#" {"temperature": 0.7, "nested": {"a": [1, 2]}} "#,
        ))
        .unwrap();
        let mut payload =
            serde_json::json!({"model": "m", "stream": true, "temperature": 0.25, "messages": []});
        checked.merge_body(&mut payload);
        assert_eq!(payload["temperature"], 0.7);
        assert_eq!(payload["nested"]["a"][1], 2);
        assert_eq!(payload["model"], "m");
        assert_eq!(payload["stream"], true);

        // Empty text or an empty object changes nothing.
        for empty in ["", "  \n", "{}"] {
            let mut same = serde_json::json!({"model": "m"});
            check(&with_body(empty)).unwrap().merge_body(&mut same);
            assert_eq!(same, serde_json::json!({"model": "m"}));
        }
    }

    #[test]
    fn extra_body_refuses_what_is_not_a_small_object_or_sets_app_fields() {
        let cases = [
            (r#"{"model": "other"}"#.to_string(), "cannot set `model`"),
            (r#"{"messages": []}"#.to_string(), "cannot set `messages`"),
            (r#"{"stream": false}"#.to_string(), "cannot set `stream`"),
            ("[1, 2]".to_string(), "JSON object"),
            ("\"text\"".to_string(), "JSON object"),
            ("{not json}".to_string(), "not valid JSON"),
            (
                format!(r#"{{"pad": "{}"}}"#, "x".repeat(MAX_EXTRA_BODY_BYTES)),
                "larger than 16 KB",
            ),
        ];
        for (body, expected) in cases {
            let err = check_err(&with_body(&body));
            assert!(err.contains(expected), "{err}");
        }
        // Keys are case-sensitive in JSON, so only the exact app fields are refused.
        assert!(check(&with_body(r#"{"Model": "x"}"#)).is_ok());
    }

    #[test]
    fn response_wait_must_be_5_to_600_seconds() {
        let with_timeout = |secs: Option<u32>| CustomAdvanced {
            timeout_secs: secs,
            ..Default::default()
        };
        assert_eq!(check(&with_timeout(None)).unwrap().timeout(), None);
        assert_eq!(
            check(&with_timeout(Some(5))).unwrap().timeout(),
            Some(Duration::from_secs(5))
        );
        assert_eq!(
            check(&with_timeout(Some(600))).unwrap().timeout(),
            Some(Duration::from_secs(600))
        );
        for bad in [0, 4, 601, u32::MAX] {
            assert!(check_err(&with_timeout(Some(bad))).contains("5 to 600"));
        }
    }

    #[test]
    fn a_long_wait_gets_a_longer_read_timeout_and_a_short_one_keeps_the_default() {
        assert_eq!(
            waiting_read_timeout(Duration::from_secs(5)),
            STREAM_READ_TIMEOUT
        );
        assert_eq!(
            waiting_read_timeout(Duration::from_secs(600)),
            Duration::from_secs(601)
        );
    }

    #[test]
    fn only_the_custom_route_uses_the_advanced_settings() {
        // Settings that the Custom route would refuse are not even read for other providers.
        let invalid = with_headers(vec![header("X-Name", "a\r\nb")]);
        let invalid_tool_name = with_tool_name("a\r\nb");
        for provider in [
            LlmProviderId::Gemini,
            LlmProviderId::Groq,
            LlmProviderId::Openrouter,
            LlmProviderId::Openai,
            LlmProviderId::Anthropic,
            LlmProviderId::Ollama,
        ] {
            assert!(
                for_provider(provider, &invalid).unwrap().is_none(),
                "{provider:?}"
            );
            assert!(
                for_provider(provider, &invalid_tool_name)
                    .unwrap()
                    .is_none(),
                "{provider:?}"
            );
        }
        assert!(for_provider(LlmProviderId::Custom, &invalid).is_err());
        assert!(for_provider(LlmProviderId::Custom, &invalid_tool_name).is_err());

        let mut routes = crate::config::settings::AppSettings::default().routes;
        for route in &mut routes {
            route.advanced = invalid.clone();
        }
        let err = check_routes(&routes).unwrap_err();
        assert!(err.contains("line break"), "{err}");
        routes.retain(|r| r.provider != LlmProviderId::Custom);
        assert!(check_routes(&routes).is_ok());
    }

    /// Accepts one connection and answers with headers at once, then sends the body later.
    async fn serve_slow_body(body_delay: Duration) -> String {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut buf = [0u8; 4096];
            let _ = socket.read(&mut buf).await;
            socket
                .write_all(b"HTTP/1.1 200 OK\r\ncontent-type: text/plain\r\ncontent-length: 4\r\nconnection: close\r\n\r\n")
                .await
                .unwrap();
            socket.flush().await.unwrap();
            tokio::time::sleep(body_delay).await;
            let _ = socket.write_all(b"done").await;
            let _ = socket.shutdown().await;
        });
        format!("http://{addr}/")
    }

    #[tokio::test]
    async fn the_wait_ends_a_request_that_never_starts_its_answer() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        // Accepts the connection and never answers.
        let server = tokio::spawn(async move {
            let (_socket, _) = listener.accept().await.unwrap();
            tokio::time::sleep(Duration::from_secs(5)).await;
        });
        let client = reqwest::Client::new();
        let err = send_with_start_wait(
            client.get(format!("http://{addr}/")),
            Some(Duration::from_millis(200)),
            "Custom",
        )
        .await
        .unwrap_err();
        assert!(
            err.contains("No answer from the Custom endpoint within 0.2 s"),
            "{err}"
        );
        server.abort();
    }

    #[tokio::test]
    async fn the_wait_never_cuts_an_answer_that_has_started() {
        let url = serve_slow_body(Duration::from_millis(600)).await;
        let client = reqwest::Client::new();
        let response =
            send_with_start_wait(client.get(url), Some(Duration::from_millis(200)), "Custom")
                .await
                .expect("the headers come at once");
        // The body comes 3 times later than the wait, and still arrives in full.
        assert_eq!(response.text().await.unwrap(), "done");
    }
}
