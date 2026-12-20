use fl_domain::{action::PluginFuture, ids::SecretLease};
use reqwest::{
    Client, Url,
    header::{HeaderName, HeaderValue},
};
use std::{fmt, time::Duration};

const MAX_RESPONSE_HEADERS: usize = 32;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HttpMethod {
    Post,
    Get,
}

pub struct HttpRequest {
    pub method: HttpMethod,
    pub timeout: Duration,
    pub(crate) endpoint: RequestEndpoint,
    pub(crate) headers: Vec<HttpHeader>,
    pub(crate) body: Option<Vec<u8>>,
}

impl HttpRequest {
    /// Only the transport may use the endpoint and header values. Keep them out of diagnostics.
    pub fn endpoint(&self) -> &[u8] {
        self.endpoint.bytes()
    }

    pub fn headers(&self) -> impl Iterator<Item = (&str, &[u8])> {
        self.headers
            .iter()
            .map(|header| (header.name.as_str(), header.value()))
    }

    pub fn body(&self) -> Option<&[u8]> {
        self.body.as_deref()
    }
}

impl fmt::Debug for HttpRequest {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("HttpRequest")
            .field("method", &self.method)
            .finish_non_exhaustive()
    }
}

pub(crate) enum RequestEndpoint {
    Public(String),
    Secret(SecretLease),
}

impl RequestEndpoint {
    fn bytes(&self) -> &[u8] {
        match self {
            Self::Public(url) => url.as_bytes(),
            Self::Secret(lease) => lease.expose(),
        }
    }

    fn parse(&self) -> Option<Url> {
        parse_endpoint(self.bytes(), matches!(self, Self::Secret(_)))
    }
}

pub(crate) struct HttpHeader {
    pub name: String,
    pub value: HeaderContents,
}

pub(crate) enum HeaderContents {
    Public(String),
    Secret(SecretLease),
}

impl HttpHeader {
    fn value(&self) -> &[u8] {
        match &self.value {
            HeaderContents::Public(value) => value.as_bytes(),
            HeaderContents::Secret(lease) => lease.expose(),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct HttpResponse {
    pub status: u16,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HttpFailure {
    InvalidRequest,
    Connect,
    Timeout,
    Unconfirmed,
}

pub trait HttpTransport: Send + Sync {
    fn send(&self, request: HttpRequest) -> PluginFuture<Result<HttpResponse, HttpFailure>>;
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
#[error("the HTTP client could not be initialized")]
pub struct ClientInitError;

pub struct ReqwestTransport {
    client: Client,
}

impl ReqwestTransport {
    pub fn new(connect_timeout: Duration) -> Result<Self, ClientInitError> {
        if !(Duration::from_millis(100)..=Duration::from_secs(30)).contains(&connect_timeout) {
            return Err(ClientInitError);
        }
        let client = Client::builder()
            .tls_backend_native()
            .http1_only()
            .http1_max_headers(MAX_RESPONSE_HEADERS)
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .no_proxy()
            .pool_max_idle_per_host(0)
            .connect_timeout(connect_timeout)
            .build()
            .map_err(|_| ClientInitError)?;
        Ok(Self { client })
    }
}

impl HttpTransport for ReqwestTransport {
    fn send(&self, request: HttpRequest) -> PluginFuture<Result<HttpResponse, HttpFailure>> {
        let client = self.client.clone();
        Box::pin(async move {
            let HttpRequest {
                method,
                timeout,
                endpoint,
                headers,
                body,
            } = request;
            let url = endpoint.parse().ok_or(HttpFailure::InvalidRequest)?;
            let method = match method {
                HttpMethod::Get => reqwest::Method::GET,
                HttpMethod::Post => reqwest::Method::POST,
            };
            let mut builder = client.request(method, url).timeout(timeout);
            for header in headers {
                let name = HeaderName::from_bytes(header.name.as_bytes())
                    .map_err(|_| HttpFailure::InvalidRequest)?;
                let mut value = HeaderValue::from_bytes(header.value())
                    .map_err(|_| HttpFailure::InvalidRequest)?;
                value.set_sensitive(matches!(header.value, HeaderContents::Secret(_)));
                builder = builder.header(name, value);
            }
            if let Some(body) = body {
                builder = builder
                    .header(reqwest::header::CONTENT_TYPE, "application/json")
                    .body(body);
            }

            // End the lease before sending. Only the HTTP client's request retains the bytes it needs.
            drop(endpoint);
            let response = builder.send().await.map_err(|error| {
                if error.is_builder() {
                    HttpFailure::InvalidRequest
                } else if error.is_timeout() {
                    HttpFailure::Timeout
                } else if error.is_connect() {
                    HttpFailure::Connect
                } else {
                    HttpFailure::Unconfirmed
                }
            })?;
            // Acknowledgement is the status line. Leave the body unread and drop the response.
            Ok(HttpResponse {
                status: response.status().as_u16(),
            })
        })
    }
}

pub(crate) fn public_endpoint(value: &str) -> Option<String> {
    parse_endpoint(value.as_bytes(), false).map(Into::into)
}

pub(crate) fn valid_secret_endpoint(lease: &SecretLease) -> bool {
    parse_endpoint(lease.expose(), true).is_some()
}

fn parse_endpoint(bytes: &[u8], allow_query: bool) -> Option<Url> {
    let text = std::str::from_utf8(bytes).ok()?;
    let authority = text
        .strip_prefix("https://")
        .or_else(|| text.strip_prefix("http://"))?
        .split(['/', '?', '#'])
        .next()?;
    if authority.is_empty()
        || authority.contains('@')
        || text.contains('\\')
        || text
            .chars()
            .any(|character| character.is_whitespace() || character.is_control())
    {
        return None;
    }

    let parsed = Url::parse(text).ok()?;
    if !parsed.has_host()
        || parsed.port() == Some(0)
        || parsed.fragment().is_some()
        || (!allow_query && parsed.query().is_some())
    {
        return None;
    }
    Some(parsed)
}

pub(crate) fn allowed_header(name: &str) -> Option<String> {
    let parsed = HeaderName::from_bytes(name.as_bytes()).ok()?;
    let lower = parsed.as_str();
    if matches!(
        lower,
        "host"
            | "connection"
            | "content-length"
            | "content-type"
            | "expect"
            | "keep-alive"
            | "proxy-authorization"
            | "proxy-connection"
            | "te"
            | "trailer"
            | "transfer-encoding"
            | "upgrade"
    ) {
        return None;
    }
    Some(lower.to_owned())
}

pub(crate) fn valid_secret_header(value: &SecretLease) -> bool {
    HeaderValue::from_bytes(value.expose()).is_ok()
}
