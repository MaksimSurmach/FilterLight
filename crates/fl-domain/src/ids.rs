use secrecy::{ExposeSecret, SecretBox};
use std::fmt;
use std::num::NonZeroU32;
use std::time::SystemTime;

macro_rules! names {
    ($($name:ident),+) => {$(
        #[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
        pub struct $name(pub String);
    )+};
}

names!(
    TargetId,
    PluginId,
    PipelineId,
    StageId,
    ActionId,
    ResourceKey,
    EntityId,
    SourceId,
    EventName
);

macro_rules! counters {
    ($($name:ident),+) => {$(
        #[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
        pub struct $name(pub u64);
    )+};
}

counters!(
    Generation,
    ExecutionId,
    IntentId,
    OperationId,
    RunId,
    ProblemId,
    EventId,
    Revision
);

#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum Game {
    Poe1,
    Poe2,
}

#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct SessionId {
    pub pid: NonZeroU32,
    pub process_start_time: SystemTime,
}

pub trait IdSource {
    /// Never wrap into another live identifier.
    fn next_id(&mut self) -> Option<u64>;
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
#[error("invalid secret reference")]
pub struct InvalidSecretRef;

/// Opaque host store reference. The credential itself is never part of a snapshot.
#[derive(Clone, Eq, PartialEq, Ord, PartialOrd)]
pub struct SecretRef(String);

impl SecretRef {
    pub fn parse(value: &str) -> Result<Self, InvalidSecretRef> {
        let path = value.strip_prefix("secret://").ok_or(InvalidSecretRef)?;
        let valid = path.split('/').all(|segment| {
            segment
                .as_bytes()
                .first()
                .is_some_and(u8::is_ascii_alphanumeric)
                && segment
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
        });
        if !valid || !path.contains('/') || value.len() > 512 {
            return Err(InvalidSecretRef);
        }
        Ok(Self(value.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for SecretRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SecretRef([redacted])")
    }
}

/// Owned by a worker only. No Clone, Display or serialization implementation.
pub struct SecretLease(SecretBox<[u8]>);

impl SecretLease {
    pub fn new(bytes: Box<[u8]>) -> Self {
        Self(SecretBox::new(bytes))
    }
    pub fn expose(&self) -> &[u8] {
        self.0.expose_secret()
    }
}

impl fmt::Debug for SecretLease {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SecretLease([redacted])")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secret_debug_is_redacted() {
        let bytes = SecretLease::new(Box::from(b"synthetic".as_slice()));
        assert_eq!(format!("{bytes:?}"), "SecretLease([redacted])");
        assert_eq!(bytes.expose(), b"synthetic");
        let reference = SecretRef::parse("secret://targets/example/token/v1").unwrap();
        assert_eq!(format!("{reference:?}"), "SecretRef([redacted])");
    }

    #[test]
    fn invalid_reference_error_never_echoes_input() {
        for value in [
            "inline",
            "secret://a",
            "secret://a/..",
            "secret://a/b?c",
            "secret://a/b\n",
            "secret://a//c",
        ] {
            assert_eq!(SecretRef::parse(value), Err(InvalidSecretRef));
        }
    }
}
