use fl_domain::{action::PluginFuture, ids::SecretLease};
use reqwest::{Client, Url, header};
use std::{fmt, time::Duration};

const MAX_RESPONSE_HEADERS: usize = 32;
const MAX_TOKEN_BYTES: usize = 8192;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HaMethod {
    Get,
    Post,
}

pub struct HaRequest {
    pub method: HaMethod,
    pub timeout: Duration,
    pub(crate) url: Url,
    pub(crate) token: SecretLease,
    pub(crate) body: Option<Vec<u8>>,
    pub(crate) response_limit: usize,
}

impl HaRequest {
    pub fn url(&self) -> &str {
        self.url.as_str()
    }

    /// Only the transport may use the credential bytes. Keep them out of diagnostics.
    pub fn token(&self) -> &[u8] {
        self.token.expose()
    }

    pub fn body(&self) -> Option<&[u8]> {
        self.body.as_deref()
    }
}

impl fmt::Debug for HaRequest {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("HaRequest")
            .field("method", &self.method)
            .finish_non_exhaustive()
    }
}

pub struct HaResponse {
    pub status: u16,
    pub retry_after: Option<String>,
    pub evidence: Vec<u8>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HaTransportFault {
    InvalidRequest,
    Connect,
    Timeout,
    Unconfirmed,
    InvalidEvidence,
}

pub trait HaTransport: Send + Sync {
    fn registry(
        &self,
        _base: Url,
        _token: SecretLease,
    ) -> PluginFuture<Result<serde_json::Value, HaTransportFault>> {
        Box::pin(async { Err(HaTransportFault::InvalidEvidence) })
    }

    fn send(&self, request: HaRequest) -> PluginFuture<Result<HaResponse, HaTransportFault>>;
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
#[error("the Home Assistant HTTP client could not be initialized")]
pub struct ClientInitError;

pub struct ReqwestHaTransport {
    client: Client,
}

impl ReqwestHaTransport {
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

impl HaTransport for ReqwestHaTransport {
    fn registry(
        &self,
        base: Url,
        token: SecretLease,
    ) -> PluginFuture<Result<serde_json::Value, HaTransportFault>> {
        Box::pin(crate::registry::load(base, token))
    }

    fn send(&self, request: HaRequest) -> PluginFuture<Result<HaResponse, HaTransportFault>> {
        let client = self.client.clone();
        Box::pin(async move {
            let HaRequest {
                method,
                url,
                token,
                body,
                timeout,
                response_limit,
            } = request;
            let mut auth = b"Bearer ".to_vec();
            auth.extend_from_slice(token.expose());
            let mut auth = header::HeaderValue::try_from(auth)
                .map_err(|_| HaTransportFault::InvalidRequest)?;
            auth.set_sensitive(true);
            drop(token);

            let optional = method == HaMethod::Post;
            let deadline = tokio::time::Instant::now() + timeout;
            let method = match method {
                HaMethod::Get => reqwest::Method::GET,
                HaMethod::Post => reqwest::Method::POST,
            };
            let mut builder = client
                .request(method, url)
                .header(header::AUTHORIZATION, auth)
                .timeout(timeout);
            if let Some(body) = body {
                builder = builder
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(body);
            }
            let mut response = builder.send().await.map_err(classify)?;
            let status = response.status().as_u16();
            let retry_after = response
                .headers()
                .get(header::RETRY_AFTER)
                .and_then(|value| value.to_str().ok())
                .filter(|value| value.len() <= 128)
                .map(str::to_owned);
            let evidence = if response_limit == 0 || !response.status().is_success() {
                Vec::new()
            } else if optional {
                // A 2xx already acknowledges the command. Do not lose the effect hold
                // to oversized, incomplete or stalled optional change metadata.
                let spare = deadline.saturating_duration_since(tokio::time::Instant::now());
                tokio::time::timeout(
                    (spare / 2).min(Duration::from_millis(100)),
                    read_evidence(&mut response, response_limit),
                )
                .await
                .ok()
                .and_then(Result::ok)
                .unwrap_or_default()
            } else {
                read_evidence(&mut response, response_limit).await?
            };
            Ok(HaResponse {
                status,
                retry_after,
                evidence,
            })
        })
    }
}

async fn read_evidence(
    response: &mut reqwest::Response,
    limit: usize,
) -> Result<Vec<u8>, HaTransportFault> {
    let mut evidence = Vec::new();
    if response
        .content_length()
        .is_some_and(|length| length > limit as u64)
    {
        return Err(HaTransportFault::InvalidEvidence);
    }
    while let Some(chunk) = response.chunk().await.map_err(classify)? {
        if chunk.len() > limit - evidence.len() {
            return Err(HaTransportFault::InvalidEvidence);
        }
        evidence.extend_from_slice(&chunk);
    }
    Ok(evidence)
}

fn classify(error: reqwest::Error) -> HaTransportFault {
    if error.is_builder() {
        HaTransportFault::InvalidRequest
    } else if error.is_timeout() {
        HaTransportFault::Timeout
    } else if error.is_connect() {
        HaTransportFault::Connect
    } else {
        HaTransportFault::Unconfirmed
    }
}

pub(crate) fn valid_token(lease: &SecretLease) -> bool {
    let token = lease.expose();
    !token.is_empty() && token.len() <= MAX_TOKEN_BYTES && token.iter().all(u8::is_ascii_graphic)
}
