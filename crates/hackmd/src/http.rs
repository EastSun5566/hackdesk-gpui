//! Sending requests to HackMD: timeouts, retries for reads, and the [`Transport`] that does the
//! actual network call.
//!
//! Everything here is async. Dropping a future cancels its request: nothing is retried and no
//! result is cached.

use crate::error::{EMPTY_NOTE, Error, ErrorKind, Result, TOO_SLOW, UNREACHABLE, error_message};
use futures::future::{BoxFuture, Either, FutureExt, select};
use futures_timer::Delay;
use serde::Serialize;
use serde_json::Value;
use std::pin::pin;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Method {
    Get,
    Post,
    Patch,
    Put,
    Delete,
}

impl Method {
    pub fn as_str(self) -> &'static str {
        match self {
            Method::Get => "GET",
            Method::Post => "POST",
            Method::Patch => "PATCH",
            Method::Put => "PUT",
            Method::Delete => "DELETE",
        }
    }
}

fn find<'a>(headers: &'a [(String, String)], name: &str) -> Option<&'a str> {
    headers.iter().find(|(key, _)| key.eq_ignore_ascii_case(name)).map(|(_, value)| value.as_str())
}

/// One HTTP request, ready to send.
#[derive(Clone, Debug)]
pub struct Request {
    pub method: Method,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Option<Vec<u8>>,
    /// HackDesk stops waiting after this long; a transport may give up then too.
    pub timeout: Duration,
}

impl Request {
    pub fn header(&self, name: &str) -> Option<&str> {
        find(&self.headers, name)
    }
}

/// One HTTP response, whatever its status.
#[derive(Clone, Debug, Default)]
pub struct Response {
    pub status: u16,
    pub status_text: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Response {
    pub fn header(&self, name: &str) -> Option<&str> {
        find(&self.headers, name)
    }
}

/// Sends requests over the network. Tests replace it with a fake.
pub trait Transport: Send + Sync + 'static {
    /// Sends one request. Fails only when no response arrived, for example when HackMD could not
    /// be reached; an error status is still a response.
    fn send(&self, request: Request) -> BoxFuture<'static, Result<Response, String>>;
}

/// The largest response body read; well above any note HackMD allows.
const MAX_RESPONSE_BYTES: u64 = 256 * 1024 * 1024;

/// A [`Transport`] that sends each request on its own thread with `ureq`, trusting the system's
/// certificates. A request whose future is dropped finishes on its thread, bounded by its
/// timeout, and its response is thrown away.
#[derive(Clone)]
pub struct UreqTransport {
    agent: ureq::Agent,
}

impl Default for UreqTransport {
    fn default() -> Self {
        use ureq::tls::{RootCerts, TlsConfig, TlsProvider};
        let tls = TlsConfig::builder()
            .provider(TlsProvider::Rustls)
            .root_certs(RootCerts::PlatformVerifier)
            .unversioned_rustls_crypto_provider(Arc::new(rustls::crypto::aws_lc_rs::default_provider()))
            .build();
        let config = ureq::config::Config::builder().http_status_as_error(false).tls_config(tls).build();
        Self { agent: ureq::Agent::new_with_config(config) }
    }
}

impl UreqTransport {
    fn run<S: ureq::AsSendBody>(
        &self,
        request: ureq::http::Request<S>,
        timeout: Duration,
    ) -> Result<Response, String> {
        let request = self.agent.configure_request(request).timeout_global(Some(timeout)).build();
        let mut response = self.agent.run(request).map_err(|e| e.to_string())?;
        let status = response.status();
        let headers = response
            .headers()
            .iter()
            .map(|(name, value)| {
                (name.as_str().to_owned(), String::from_utf8_lossy(value.as_bytes()).into_owned())
            })
            .collect();
        let body = response
            .body_mut()
            .with_config()
            .limit(MAX_RESPONSE_BYTES)
            .read_to_vec()
            .map_err(|e| e.to_string())?;
        Ok(Response {
            status: status.as_u16(),
            status_text: status.canonical_reason().unwrap_or_default().to_owned(),
            headers,
            body,
        })
    }

    fn send_blocking(&self, request: Request) -> Result<Response, String> {
        let mut builder = ureq::http::Request::builder().method(request.method.as_str()).uri(&request.url);
        for (name, value) in &request.headers {
            builder = builder.header(name, value);
        }
        // A little longer than HackDesk waits, so the thread ends soon after it stops waiting.
        let timeout = request.timeout + Duration::from_secs(1);
        match request.body {
            Some(body) => self.run(builder.body(body).map_err(|e| e.to_string())?, timeout),
            None => self.run(builder.body(()).map_err(|e| e.to_string())?, timeout),
        }
    }
}

impl Transport for UreqTransport {
    fn send(&self, request: Request) -> BoxFuture<'static, Result<Response, String>> {
        let (sender, receiver) = futures::channel::oneshot::channel();
        let transport = self.clone();
        std::thread::spawn(move || {
            let _ = sender.send(transport.send_blocking(request));
        });
        async move { receiver.await.unwrap_or_else(|_| Err("The request thread stopped.".into())) }.boxed()
    }
}

/// `encodeURIComponent`: escapes everything except letters, digits and `-_.!~*'()`.
pub fn encode_component(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        match byte {
            b'A'..=b'Z'
            | b'a'..=b'z'
            | b'0'..=b'9'
            | b'-'
            | b'_'
            | b'.'
            | b'!'
            | b'~'
            | b'*'
            | b'\''
            | b'('
            | b')' => out.push(byte as char),
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

/// A trimmed path segment, escaped.
pub fn encode_segment(value: &str) -> String {
    encode_component(value.trim())
}

/// A query string as `URLSearchParams` writes it: spaces become `+`.
pub fn query(pairs: &[(&str, String)]) -> String {
    let encode = |text: &str| {
        let mut out = String::new();
        for byte in text.bytes() {
            match byte {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'*' => out.push(byte as char),
                b' ' => out.push('+'),
                _ => out.push_str(&format!("%{byte:02X}")),
            }
        }
        out
    };
    pairs
        .iter()
        .map(|(key, value)| format!("{}={}", encode(key), encode(value)))
        .collect::<Vec<_>>()
        .join("&")
}

/// How the service talks to HackMD.
#[derive(Clone, Debug)]
pub struct Options {
    pub base_url: String,
    /// How long one request may take.
    pub timeout: Duration,
    /// How many times a read is sent before it fails.
    pub read_attempts: u32,
    /// How long a read may take in all, retries and waits included.
    pub read_budget: Duration,
    /// How long an image upload may take.
    pub upload_timeout: Duration,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            base_url: "https://api.hackmd.io/v1".into(),
            timeout: Duration::from_secs(20),
            read_attempts: 3,
            read_budget: Duration::from_secs(30),
            upload_timeout: Duration::from_secs(60),
        }
    }
}

/// Reads the API token to send; the error is shown as is.
pub type TokenSource = Arc<dyn Fn() -> Result<String, String> + Send + Sync>;

pub(crate) enum Body {
    Json(Vec<u8>),
    Multipart { boundary: String, bytes: Vec<u8> },
}

/// A request to the HackMD API, before the token and base URL are added.
pub(crate) struct Call {
    method: Method,
    path: String,
    body: Option<Body>,
    headers: Vec<(String, String)>,
    timeout: Option<Duration>,
    token: Option<String>,
}

impl Call {
    pub fn new(method: Method, path: impl Into<String>) -> Self {
        Self { method, path: path.into(), body: None, headers: Vec::new(), timeout: None, token: None }
    }

    pub fn get(path: impl Into<String>) -> Self {
        Self::new(Method::Get, path)
    }

    pub fn json(mut self, body: &impl Serialize) -> Self {
        self.body = Some(Body::Json(serde_json::to_vec(body).expect("request bodies serialize")));
        self
    }

    pub fn body(mut self, body: Body) -> Self {
        self.body = Some(body);
        self
    }

    pub fn header(mut self, name: &str, value: &str) -> Self {
        self.headers.push((name.into(), value.into()));
        self
    }

    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = Some(timeout);
        self
    }

    /// Sends this token instead of the stored one.
    pub fn token(mut self, token: &str) -> Self {
        self.token = Some(token.into());
        self
    }
}

/// What came back: the status, the ETag and the JSON body, if any. A 304 has no body.
pub(crate) struct Answer {
    pub status: u16,
    pub etag: Option<String>,
    pub data: Option<Value>,
}

impl Answer {
    /// The note in the body; a missing note is an error.
    pub fn document(self) -> Result<crate::model::Document> {
        let data = self.data.ok_or_else(|| Error::other(EMPTY_NOTE))?;
        Ok(crate::map::document(&crate::map::unwrap_response(data), self.etag))
    }
}

/// `Retry-After` as seconds or an HTTP date.
fn retry_after(value: Option<&str>) -> Option<Duration> {
    let value = value?.trim();
    if !value.is_empty() && value.bytes().all(|b| b.is_ascii_digit()) {
        return value.parse().ok().map(Duration::from_secs);
    }
    let at = httpdate::parse_http_date(value).ok()?;
    Some(at.duration_since(SystemTime::now()).unwrap_or_default())
}

pub(crate) struct Client {
    pub options: Options,
    transport: Arc<dyn Transport>,
    token: TokenSource,
}

impl Client {
    pub fn new(transport: Arc<dyn Transport>, token: TokenSource, options: Options) -> Self {
        Self { options, transport, token }
    }

    /// Sends a call once and reads its answer.
    async fn attempt(&self, call: &Call) -> Result<Answer> {
        let token = match &call.token {
            Some(token) => token.clone(),
            None => (self.token)().map_err(Error::other)?,
        };
        let mut headers = vec![("Authorization".to_owned(), format!("Bearer {token}"))];
        let body = match &call.body {
            Some(Body::Json(bytes)) => {
                headers.push(("Content-Type".into(), "application/json".into()));
                Some(bytes.clone())
            }
            Some(Body::Multipart { boundary, bytes }) => {
                headers.push(("Content-Type".into(), format!("multipart/form-data; boundary={boundary}")));
                Some(bytes.clone())
            }
            None => None,
        };
        headers.extend(call.headers.iter().cloned());
        let timeout = call.timeout.unwrap_or(self.options.timeout);
        let request = Request {
            method: call.method,
            url: format!("{}{}", self.options.base_url, call.path),
            headers,
            body,
            timeout,
        };
        let response = match select(self.transport.send(request), Delay::new(timeout)).await {
            Either::Left((Ok(response), _)) => response,
            Either::Left((Err(_), _)) => return Err(Error::new(ErrorKind::Network, UNREACHABLE)),
            Either::Right(_) => return Err(Error::new(ErrorKind::Timeout, TOO_SLOW)),
        };

        let etag = response.header("ETag").map(str::to_owned);
        let status = response.status;
        if status == 304 {
            return Ok(Answer { status, etag, data: None });
        }
        if !(200..300).contains(&status) {
            let body = serde_json::from_slice::<Value>(&response.body).ok().filter(|v| !v.is_null());
            return Err(Error::new(
                ErrorKind::Status {
                    status,
                    retry_after: retry_after(response.header("Retry-After")),
                    body: body.clone(),
                },
                error_message(status, &response.status_text, body.as_ref()),
            ));
        }
        if status == 204 || response.body.is_empty() {
            return Ok(Answer { status, etag, data: None });
        }
        let data = serde_json::from_slice(&response.body)
            .map_err(|_| Error::other("HackMD sent a response HackDesk could not read."))?;
        Ok(Answer { status, etag, data: Some(data) })
    }

    /// Sends a call. Only reads are retried, and a read's whole time is bounded by
    /// `read_budget`, waits included.
    pub async fn send(&self, call: Call) -> Result<Answer> {
        if call.method != Method::Get {
            return self.attempt(&call).await;
        }
        let deadline = Instant::now() + self.options.read_budget;
        let attempts = async {
            for attempt in 1.. {
                let error = match self.attempt(&call).await {
                    Ok(answer) => return Ok(answer),
                    Err(error) => error,
                };
                if !error.is_retryable() || attempt >= self.options.read_attempts {
                    return Err(error);
                }
                let delay = error.retry_after().unwrap_or(Duration::from_millis(250 * 4u64.pow(attempt - 1)));
                // Never retry sooner than HackMD asked just to fit the budget.
                if Instant::now() + delay >= deadline {
                    return Err(error);
                }
                Delay::new(delay).await;
            }
            unreachable!("the loop returns")
        };
        match select(pin!(attempts), Delay::new(self.options.read_budget)).await {
            Either::Left((result, _)) => result,
            Either::Right(_) => Err(Error::new(ErrorKind::Timeout, TOO_SLOW)),
        }
    }

    /// Sends a call and returns its JSON body, if any.
    pub async fn data(&self, call: Call) -> Result<Option<Value>> {
        Ok(self.send(call).await?.data)
    }
}
