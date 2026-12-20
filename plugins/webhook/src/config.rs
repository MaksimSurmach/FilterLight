use crate::{MAX_JSON_BYTES, WEBHOOK_INVALID_CONFIG, transport};
use fl_domain::{
    action::{FieldViolation, ValidateContext},
    ids::SecretRef,
};
use serde::{Deserialize, Deserializer};
use std::collections::{BTreeMap, BTreeSet};

const MAX_SECRET_HEADERS: usize = 32;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Config {
    #[serde(default, deserialize_with = "decode_setting")]
    url: Option<String>,
    #[serde(default, deserialize_with = "decode_setting")]
    health_url: Option<String>,
    #[serde(default, deserialize_with = "decode_setting")]
    method: Option<Method>,
    #[serde(default, deserialize_with = "decode_setting")]
    expected_statuses: Option<Vec<u16>>,
    #[serde(default, deserialize_with = "decode_setting")]
    idempotency_key_header: Option<String>,
}

fn decode_setting<'de, T: Deserialize<'de>, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<T>, D::Error> {
    T::deserialize(deserializer).map(Some)
}

#[derive(Deserialize)]
enum Method {
    #[serde(rename = "POST")]
    Post,
}

#[derive(Clone, Eq, PartialEq)]
pub(crate) enum Endpoint {
    Public(String),
    Secret(SecretRef),
}

pub(crate) struct Target {
    pub url: Endpoint,
    pub health_url: Option<Endpoint>,
    pub expected_statuses: Option<BTreeSet<u16>>,
    pub idempotency_key_header: Option<String>,
    pub headers: BTreeMap<String, SecretRef>,
}

impl Target {
    pub fn parse(ctx: &ValidateContext) -> Result<Self, FieldViolation> {
        if ctx.config.len() > MAX_JSON_BYTES || ctx.references.len() > MAX_SECRET_HEADERS + 2 {
            return Err(violation("/config"));
        }
        let config: Config = serde_json::from_str(&ctx.config).map_err(|_| violation("/config"))?;
        let Config {
            url,
            health_url,
            method: _method,
            expected_statuses,
            idempotency_key_header,
        } = config;
        let url = endpoint(url, ctx.references.get("url"), "/config/url")?
            .ok_or_else(|| violation("/config/url"))?;
        let health_url = endpoint(
            health_url,
            ctx.references.get("healthUrl"),
            "/config/healthUrl",
        )?;
        if health_url.as_ref() == Some(&url) {
            return Err(violation("/config/healthUrl"));
        }

        let expected_statuses = if let Some(values) = expected_statuses {
            let statuses: BTreeSet<_> = values.iter().copied().collect();
            if values.is_empty()
                || values.len() != statuses.len()
                || !values.iter().all(|status| (100..=599).contains(status))
            {
                return Err(violation("/config/expectedStatuses"));
            }
            Some(statuses)
        } else {
            None
        };

        let idempotency_key_header = idempotency_key_header
            .as_deref()
            .map(|name| {
                transport::allowed_header(name)
                    .ok_or_else(|| violation("/config/idempotencyKeyHeader"))
            })
            .transpose()?;

        let mut headers = BTreeMap::new();
        for (slot, reference) in &ctx.references {
            if matches!(slot.as_str(), "url" | "healthUrl") {
                continue;
            }
            let header = slot
                .strip_prefix("headers.")
                .and_then(transport::allowed_header)
                .ok_or_else(|| violation("/secrets/headers"))?;
            if idempotency_key_header.as_ref() == Some(&header)
                || headers.insert(header, reference.clone()).is_some()
            {
                return Err(violation("/secrets/headers"));
            }
        }
        if headers.len() > MAX_SECRET_HEADERS {
            return Err(violation("/secrets/headers"));
        }
        Ok(Self {
            url,
            health_url,
            expected_statuses,
            idempotency_key_header,
            headers,
        })
    }

    pub fn accepts(&self, status: u16) -> bool {
        self.expected_statuses.as_ref().map_or_else(
            || (200..300).contains(&status),
            |expected| expected.contains(&status),
        )
    }
}

fn endpoint(
    public: Option<String>,
    secret: Option<&SecretRef>,
    path: &str,
) -> Result<Option<Endpoint>, FieldViolation> {
    match (public, secret) {
        (Some(_), Some(_)) => Err(violation(path)),
        (Some(url), None) => transport::public_endpoint(&url)
            .map(|url| Some(Endpoint::Public(url)))
            .ok_or_else(|| violation(path)),
        (None, Some(reference)) => Ok(Some(Endpoint::Secret(reference.clone()))),
        (None, None) => Ok(None),
    }
}

fn violation(path: &str) -> FieldViolation {
    FieldViolation {
        path: path.into(),
        code: WEBHOOK_INVALID_CONFIG.0.0,
    }
}
