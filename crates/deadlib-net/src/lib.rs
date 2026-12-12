pub mod websocket;

#[cfg(test)]
use serde::de::DeserializeOwned;
use std::error::Error;
use std::fmt::{self, Display, Formatter};
use std::io::Read;
use std::time::Duration;

pub const DEFAULT_REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
/// What a pooled agent keeps open in all, at the least: ureq's own default.
const MIN_IDLE_CONNECTIONS: usize = 10;

const MAX_LOG_CHARS: usize = 256;
pub type HttpAgent = ureq::Agent;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AgentConfig {
    pub timeout: Duration,
}

impl Default for AgentConfig {
    fn default() -> Self {
        Self {
            timeout: DEFAULT_REQUEST_TIMEOUT,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NetworkError {
    Timeout,
    HttpStatus(u16),
    Request(String),
    Decode(String),
}

impl Display for NetworkError {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::Timeout => f.write_str("request timed out"),
            Self::HttpStatus(status) => write!(f, "http status {status}"),
            Self::Request(message) => f.write_str(message),
            Self::Decode(message) => write!(f, "decode error: {message}"),
        }
    }
}

impl Error for NetworkError {}

#[inline(always)]
#[must_use]
pub fn is_timeout_message(text: &str) -> bool {
    let bytes = text.as_bytes();
    let mut offset = 0;
    while let Some(relative) = deadlib_text::bytes::find2(b't', b'T', &bytes[offset..]) {
        let start = offset + relative;
        let candidate = &bytes[start..];
        // Both forms share this ASCII-case-folded four-byte prefix.
        if candidate.first_chunk::<4>().is_some_and(|prefix| {
            u32::from_le_bytes(*prefix) | 0x2020_2020 == u32::from_le_bytes(*b"time")
        }) && (candidate[4..]
            .get(..3)
            .is_some_and(|suffix| suffix.eq_ignore_ascii_case(b"out"))
            || candidate[4..]
                .get(..5)
                .is_some_and(|suffix| suffix.eq_ignore_ascii_case(b"d out")))
        {
            return true;
        }
        offset = start + 1;
    }
    false
}

#[inline(always)]
#[must_use]
pub fn request_error(message: String) -> NetworkError {
    if is_timeout_message(message.as_str()) {
        NetworkError::Timeout
    } else {
        NetworkError::Request(message)
    }
}

#[must_use]
pub fn error_from_ureq(error: ureq::Error) -> NetworkError {
    match error {
        ureq::Error::StatusCode(status) => NetworkError::HttpStatus(status),
        other => request_error(other.to_string()),
    }
}

#[inline(always)]
fn ensure_success(status: u16) -> Result<(), NetworkError> {
    if (200..300).contains(&status) {
        Ok(())
    } else {
        Err(NetworkError::HttpStatus(status))
    }
}

#[cfg(test)]
fn read_json_body<T>(response: ureq::http::Response<ureq::Body>) -> Result<T, NetworkError>
where
    T: DeserializeOwned,
{
    response
        .into_body()
        .read_json()
        .map_err(|error| NetworkError::Decode(error.to_string()))
}

/// Read a typed native JSON response with the same 10 MiB body limit as
/// ureq's JSON reader. Buffering allows the native slice decoder to avoid
/// per-byte stream reads, including for chunked responses.
pub fn read_native_json_body<T>(
    response: ureq::http::Response<ureq::Body>,
) -> Result<T, NetworkError>
where
    T: for<'de> deadlib_serialize::json::Decode<'de>,
{
    const JSON_BODY_LIMIT: u64 = 10 * 1024 * 1024;
    let mut body = response.into_body();
    // ureq's previous read_json buffered known bodies no larger than a
    // third of the limit, and wrapped stream read errors as JSON errors.
    let was_buffered = body
        .content_length()
        .is_some_and(|len| len <= JSON_BODY_LIMIT / 3);
    let mut bytes = Vec::new();
    let mut reader = body.with_config().limit(JSON_BODY_LIMIT).reader();
    if let Err(error) = reader.read_to_end(&mut bytes) {
        if was_buffered {
            return Err(NetworkError::Decode(ureq::Error::from(error).to_string()));
        }
        return Err(streamed_json_read_error::<T>(&bytes, error));
    }
    deadlib_serialize::json::decode_slice(&bytes)
        .map_err(|error| NetworkError::Decode(format!("json: {error}")))
}

// A streamed reference decoder could fail before the body read finished.
// Retain its schema/syntax failure when the buffered prefix already has one,
// or locate a read error inside an incomplete document. A read error while
// waiting for the end of an otherwise complete body has no JSON position.
#[cold]
fn streamed_json_read_error<T>(bytes: &[u8], error: std::io::Error) -> NetworkError
where
    T: for<'de> deadlib_serialize::json::Decode<'de>,
{
    match deadlib_serialize::json::decode_slice::<T>(bytes) {
        Err(parse) if !parse.is_eof() => NetworkError::Decode(format!("json: {parse}")),
        Err(parse)
            if bytes
                .iter()
                .any(|b| !matches!(b, b' ' | b'\t' | b'\r' | b'\n')) =>
        {
            NetworkError::Decode(format!(
                "json: {error} at line {} column {}",
                parse.line(),
                parse.column()
            ))
        }
        _ => NetworkError::Decode(format!("json: {error}")),
    }
}

#[must_use]
pub fn read_text_body_or_empty(response: ureq::http::Response<ureq::Body>) -> String {
    response.into_body().read_to_string().unwrap_or_default()
}

/// Reads a UTF-8 response body without allowing an untrusted endpoint to grow
/// memory beyond `max_bytes`.
pub fn read_text_body_bounded(
    response: ureq::http::Response<ureq::Body>,
    max_bytes: usize,
) -> Result<String, NetworkError> {
    let mut body = response.into_body();
    let max_bytes_u64 = u64::try_from(max_bytes).unwrap_or(u64::MAX);
    let declared_len = body.content_length();
    if declared_len.is_some_and(|len| len > max_bytes_u64) {
        return Err(body_too_large(max_bytes));
    }
    let initial_capacity = declared_len
        .and_then(|len| usize::try_from(len).ok())
        .unwrap_or_else(|| max_bytes.min(64 * 1024));
    read_utf8_body_bounded(body.as_reader(), max_bytes, initial_capacity)
}

/// Reads a binary response body without allowing an untrusted endpoint to grow
/// memory beyond `max_bytes`.
pub fn read_bytes_body_bounded(
    response: ureq::http::Response<ureq::Body>,
    max_bytes: usize,
) -> Result<Box<[u8]>, NetworkError> {
    let mut body = response.into_body();
    let max_bytes_u64 = u64::try_from(max_bytes).unwrap_or(u64::MAX);
    let declared_len = body.content_length();
    if declared_len.is_some_and(|len| len > max_bytes_u64) {
        return Err(body_too_large(max_bytes));
    }
    let initial_capacity = declared_len
        .and_then(|len| usize::try_from(len).ok())
        .unwrap_or_else(|| max_bytes.min(64 * 1024));
    read_binary_body_bounded(body.as_reader(), max_bytes, initial_capacity)
}

fn read_binary_body_bounded(
    reader: impl Read,
    max_bytes: usize,
    initial_capacity: usize,
) -> Result<Box<[u8]>, NetworkError> {
    let limit = u64::try_from(max_bytes)
        .unwrap_or(u64::MAX)
        .saturating_add(1);
    let mut bytes = Vec::with_capacity(initial_capacity.min(max_bytes.saturating_add(1)));
    let mut reader = reader.take(limit);
    reader
        .read_to_end(&mut bytes)
        .map_err(|error| request_error(error.to_string()))?;
    if bytes.len() > max_bytes {
        return Err(body_too_large(max_bytes));
    }
    Ok(bytes.into_boxed_slice())
}

fn read_utf8_body_bounded(
    reader: impl Read,
    max_bytes: usize,
    initial_capacity: usize,
) -> Result<String, NetworkError> {
    let limit = u64::try_from(max_bytes)
        .unwrap_or(u64::MAX)
        .saturating_add(1);
    let mut bytes = Vec::with_capacity(initial_capacity.min(max_bytes.saturating_add(1)));
    let mut reader = reader.take(limit);
    reader
        .read_to_end(&mut bytes)
        .map_err(|error| request_error(error.to_string()))?;
    if bytes.len() > max_bytes {
        return Err(body_too_large(max_bytes));
    }
    String::from_utf8(bytes).map_err(|error| NetworkError::Decode(error.to_string()))
}

#[inline]
fn body_too_large(max_bytes: usize) -> NetworkError {
    NetworkError::Decode(format!("response body exceeds {max_bytes} bytes"))
}

#[must_use]
pub fn log_body_snippet(text: impl Into<String>) -> String {
    let mut text = text.into();
    if text.len() <= MAX_LOG_CHARS {
        return text;
    }
    let end = if text.as_bytes()[..MAX_LOG_CHARS].is_ascii() {
        // An ASCII prefix has one byte per character and ends on a boundary.
        MAX_LOG_CHARS
    } else if let Some((end, _)) = text.char_indices().nth(MAX_LOG_CHARS) {
        end
    } else {
        return text;
    };
    text.truncate(end);
    text
}

#[must_use]
pub fn build_agent(config: AgentConfig, user_agent: impl AsRef<str>) -> ureq::Agent {
    ureq::Agent::config_builder()
        .user_agent(user_agent)
        .timeout_global(Some(config.timeout))
        .build()
        .into()
}

/// [`build_agent`], with connecting held to `connect` as well: for requests
/// nobody waits on, which give up on a server that does not answer well
/// before the whole-request deadline.
#[must_use]
pub fn build_agent_with_connect(
    config: AgentConfig,
    connect: Duration,
    user_agent: impl AsRef<str>,
) -> ureq::Agent {
    ureq::Agent::config_builder()
        .user_agent(user_agent)
        .timeout_global(Some(config.timeout))
        .timeout_connect(Some(connect))
        .build()
        .into()
}

/// [`build_agent`], keeping up to `per_host` connections to one site open
/// between requests, for a caller that asks one site that many things at
/// once: each asks over a connection already open, where the shared agents
/// keep three and the rest connect afresh every time -- which, on a page the
/// site answers in a tenth of a second, costs more than the answer.
#[must_use]
pub fn build_agent_with_pool(
    config: AgentConfig,
    per_host: usize,
    user_agent: impl AsRef<str>,
) -> ureq::Agent {
    ureq::Agent::config_builder()
        .user_agent(user_agent)
        .timeout_global(Some(config.timeout))
        .max_idle_connections(per_host.max(MIN_IDLE_CONNECTIONS))
        .max_idle_connections_per_host(per_host)
        .build()
        .into()
}

/// An agent for streaming downloads with bounded connection setup.
#[must_use]
pub fn build_streaming_agent(
    connect: Duration,
    resolve: Duration,
    user_agent: impl AsRef<str>,
) -> ureq::Agent {
    ureq::Agent::config_builder()
        .user_agent(user_agent)
        .timeout_connect(Some(connect))
        .timeout_resolve(Some(resolve))
        .build()
        .into()
}

pub fn get_json_with<T>(agent: &ureq::Agent, url: &str) -> Result<T, NetworkError>
where
    T: for<'de> deadlib_serialize::json::Decode<'de>,
{
    let response = agent.get(url).call().map_err(error_from_ureq)?;
    ensure_success(response.status().as_u16())?;
    read_native_json_body(response)
}

pub fn post_json_with<B, T>(agent: &ureq::Agent, url: &str, body: &B) -> Result<T, NetworkError>
where
    B: deadlib_serialize::json::Encode + ?Sized,
    T: for<'de> deadlib_serialize::json::Decode<'de>,
{
    // ureq's preceding send_json emits pretty JSON.
    let bytes = deadlib_serialize::json::to_vec_pretty(body);
    post_json_bytes_with(agent, url, &bytes)
}

/// Post already-encoded native JSON without another allocation or copy.
pub fn post_json_bytes_with<T>(
    agent: &ureq::Agent,
    url: &str,
    body: &[u8],
) -> Result<T, NetworkError>
where
    T: for<'de> deadlib_serialize::json::Decode<'de>,
{
    let response = agent
        .post(url)
        .header("Content-Type", "application/json")
        .send(body)
        .map_err(error_from_ureq)?;
    ensure_success(response.status().as_u16())?;
    read_native_json_body(response)
}

#[cfg(test)]
mod tests {
    use super::*;

    const USER_AGENT: &str = "Example/1.0";

    fn assert_user_agent(agent: &ureq::Agent) {
        match agent.config().user_agent() {
            ureq::config::AutoHeaderValue::Provided(value) => {
                assert_eq!(value.as_str(), USER_AGENT);
            }
            other => panic!("expected configured User-Agent, got {other:?}"),
        }
    }

    #[test]
    fn agents_use_the_supplied_user_agent_and_settings() {
        assert_user_agent(&build_agent(AgentConfig::default(), USER_AGENT));
        let stream =
            build_streaming_agent(Duration::from_secs(12), Duration::from_secs(8), USER_AGENT);
        assert_user_agent(&stream);
        let timeouts = stream.config().timeouts();
        assert_eq!(timeouts.global, None);
        assert_eq!(timeouts.connect, Some(Duration::from_secs(12)));
        assert_eq!(timeouts.resolve, Some(Duration::from_secs(8)));
        let short = build_agent_with_connect(
            AgentConfig {
                timeout: Duration::from_secs(15),
            },
            Duration::from_secs(10),
            USER_AGENT,
        );
        assert_user_agent(&short);
        let timeouts = short.config().timeouts();
        assert_eq!(timeouts.global, Some(Duration::from_secs(15)));
        assert_eq!(timeouts.connect, Some(Duration::from_secs(10)));

        let pooled = build_agent_with_pool(AgentConfig::default(), 8, USER_AGENT);
        assert_user_agent(&pooled);
        assert_eq!(pooled.config().max_idle_connections_per_host(), 8);
        assert_eq!(pooled.config().max_idle_connections(), MIN_IDLE_CONNECTIONS);
        let wide = build_agent_with_pool(AgentConfig::default(), 16, USER_AGENT);
        assert_eq!(
            wide.config().max_idle_connections(),
            16,
            "room for every one"
        );
        assert_eq!(
            pooled.config().timeouts().global,
            Some(DEFAULT_REQUEST_TIMEOUT)
        );
    }

    #[test]
    fn is_timeout_message_accepts_common_timeout_text() {
        assert!(is_timeout_message("request timed out"));
        assert!(is_timeout_message("Timeout reading body"));
        assert!(is_timeout_message("HTTP TIMEOUT"));
        assert!(is_timeout_message("prefix TiMeD OuT suffix"));
        assert!(is_timeout_message("prefixTIMEOUTsuffix"));
        assert!(is_timeout_message("request timed outside the limit"));
        assert!(!is_timeout_message("connection refused"));
        assert!(!is_timeout_message("time out"));
        assert!(!is_timeout_message("t-i-m-e-o-u-t"));
        assert!(!is_timeout_message("tİmeout"));
    }

    #[test]
    fn request_error_maps_timeout_messages() {
        assert_eq!(
            request_error("timed out while connecting".to_string()),
            NetworkError::Timeout
        );
        assert_eq!(
            request_error("connection refused".to_string()),
            NetworkError::Request("connection refused".to_string())
        );
    }

    #[test]
    fn error_from_ureq_preserves_http_status() {
        assert_eq!(
            error_from_ureq(ureq::Error::StatusCode(404)),
            NetworkError::HttpStatus(404)
        );
    }

    #[test]
    fn read_json_body_decodes_response() {
        let response = ureq::http::Response::builder()
            .status(200)
            .header("content-type", "application/json")
            .body(
                ureq::Body::builder()
                    .mime_type("application/json")
                    .data(r#"{"message":"ok"}"#),
            )
            .expect("response");

        #[derive(serde::Deserialize)]
        struct Payload {
            message: String,
        }

        let payload: Payload = read_json_body(response).expect("decode json");
        assert_eq!(payload.message, "ok");
    }

    #[derive(Debug, PartialEq, Eq, serde::Deserialize)]
    struct NativeJsonFixture {
        message: String,
        #[serde(default)]
        count: Option<u64>,
    }

    deadlib_serialize::json_decode_struct!(impl<'de> NativeJsonFixture, "NativeJsonFixture", {
        message: required => "message",
        count: default => "count",
    });

    fn fixture_response(bytes: Vec<u8>, streamed: bool) -> ureq::http::Response<ureq::Body> {
        let body = if streamed {
            ureq::Body::builder().reader(std::io::Cursor::new(bytes))
        } else {
            ureq::Body::builder().data(bytes)
        };
        ureq::http::Response::builder()
            .status(200)
            .header("content-type", "application/json")
            .body(body)
            .unwrap()
    }

    #[test]
    fn native_json_body_matches_buffered_and_streamed_reference() {
        let mut cases: Vec<Vec<u8>> = [
            br#"{"message":"ok"}"#.as_slice(),
            br#"{"message":"caf\u00e9","count":18446744073709551615}"#,
            br#"{"message":"ok","ignored":1e9999,"other":"\ud800"}"#,
            br#"{"message":false}"#,
            br#"{"message":"ok","message" }"#,
            br#"{"message":"ok"} trailing"#,
            b"{}",
            b"{",
            b"",
        ]
        .into_iter()
        .map(<[u8]>::to_vec)
        .collect();
        let mut invalid_utf8 = br#"{"message":"x"}"#.to_vec();
        let at = invalid_utf8.iter().position(|&b| b == b'x').unwrap();
        invalid_utf8[at] = 0xff;
        cases.push(invalid_utf8);
        for bytes in cases {
            for streamed in [false, true] {
                let old =
                    read_json_body::<NativeJsonFixture>(fixture_response(bytes.clone(), streamed));
                let new = read_native_json_body::<NativeJsonFixture>(fixture_response(
                    bytes.clone(),
                    streamed,
                ));
                assert_eq!(
                    old,
                    new,
                    "streamed={streamed}: {:?}",
                    String::from_utf8_lossy(&bytes)
                );
            }
        }
    }

    #[test]
    fn native_json_body_retains_response_limit_and_read_errors() {
        const LIMIT: usize = 10 * 1024 * 1024;
        for size in [LIMIT, LIMIT + 1] {
            let mut bytes = br#"{"message":"ok"}"#.to_vec();
            bytes.resize(size, b' ');
            for streamed in [false, true] {
                assert_eq!(
                    read_json_body::<NativeJsonFixture>(fixture_response(bytes.clone(), streamed)),
                    read_native_json_body::<NativeJsonFixture>(fixture_response(
                        bytes.clone(),
                        streamed
                    )),
                    "size={size}, streamed={streamed}",
                );
            }
        }

        struct Broken(std::io::Cursor<Vec<u8>>);
        impl Read for Broken {
            fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
                let n = self.0.read(buffer)?;
                if n == 0 {
                    Err(std::io::Error::other("fixture body read failed"))
                } else {
                    Ok(n)
                }
            }
        }
        for text in [
            "  {\n  \"message\":\"partial\"\n}  ",
            r#"{"message":"caf\u00e9"}"#,
            r#"{"message":"ok","other":[1,2,3]}"#,
            r#"{"message":"ok","count":18446744073709551615}"#,
            r#"{"message":false,"other":1}"#,
        ] {
            for end in 0..=text.len() {
                let response = || {
                    ureq::http::Response::builder()
                        .status(200)
                        .body(ureq::Body::builder().reader(Broken(std::io::Cursor::new(
                            text.as_bytes()[..end].to_vec(),
                        ))))
                        .unwrap()
                };
                assert_eq!(
                    read_json_body::<NativeJsonFixture>(response()),
                    read_native_json_body::<NativeJsonFixture>(response()),
                    "broken after {:?}",
                    &text[..end],
                );
            }
        }
    }

    #[test]
    fn read_text_body_or_empty_reads_response_text() {
        let response = ureq::http::Response::builder()
            .status(200)
            .header("content-type", "text/plain")
            .body(ureq::Body::builder().mime_type("text/plain").data("ok"))
            .expect("response");

        assert_eq!(read_text_body_or_empty(response), "ok");
    }

    #[test]
    fn bounded_text_body_accepts_the_limit() {
        let response = ureq::http::Response::builder()
            .status(200)
            .body(ureq::Body::builder().data("four"))
            .expect("response");

        assert_eq!(read_text_body_bounded(response, 4).unwrap(), "four");
    }

    #[test]
    fn bounded_text_body_rejects_one_byte_over_the_limit() {
        let response = ureq::http::Response::builder()
            .status(200)
            .body(ureq::Body::builder().reader(std::io::Cursor::new(b"five!".to_vec())))
            .expect("response");

        assert!(matches!(
            read_text_body_bounded(response, 4),
            Err(NetworkError::Decode(message)) if message.contains("exceeds 4 bytes")
        ));
    }

    #[test]
    fn bounded_text_body_rejects_declared_oversize_without_reading() {
        let response = ureq::http::Response::builder()
            .status(200)
            .body(ureq::Body::builder().data("known length"))
            .expect("response");

        assert!(matches!(
            read_text_body_bounded(response, 4),
            Err(NetworkError::Decode(message)) if message == "response body exceeds 4 bytes"
        ));
    }

    #[test]
    fn bounded_binary_body_accepts_the_limit_and_rejects_oversize() {
        let response = ureq::http::Response::builder()
            .status(200)
            .body(ureq::Body::builder().data([1_u8, 2, 3, 4]))
            .expect("response");
        assert_eq!(
            read_bytes_body_bounded(response, 4).unwrap().as_ref(),
            &[1, 2, 3, 4]
        );

        let response = ureq::http::Response::builder()
            .status(200)
            .body(ureq::Body::builder().data([1_u8, 2, 3, 4, 5]))
            .expect("response");
        assert!(matches!(
            read_bytes_body_bounded(response, 4),
            Err(NetworkError::Decode(message)) if message.contains("exceeds 4 bytes")
        ));
    }

    #[test]
    fn log_body_snippet_caps_long_text() {
        let text = "a".repeat(300);
        assert_eq!(log_body_snippet(text).len(), 256);
        assert!(log_body_snippet(String::new()).is_empty());
        assert_eq!(log_body_snippet("short"), "short");

        let unicode = "é".repeat(300);
        let snippet = log_body_snippet(unicode);
        assert_eq!(snippet.chars().count(), 256);
        assert!(snippet.is_char_boundary(snippet.len()));
    }
}
