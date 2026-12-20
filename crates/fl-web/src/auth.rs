use crate::ActorSession;
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use std::fmt;
use std::time::{Duration, Instant};
use subtle::ConstantTimeEq;
use zeroize::Zeroizing;

const TOKEN_BYTES: usize = 32;
const ENCODED_BYTES: usize = 43;
const MAX_LAUNCH_CODES: usize = 32;
const MAX_SESSIONS: usize = 16;
pub(crate) const MAX_CONNECTIONS: usize = 8;
const LAUNCH_TTL: Duration = Duration::from_secs(60);
const SESSION_IDLE_TTL: Duration = Duration::from_secs(30 * 60);

#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
pub enum AuthFault {
    #[error("authorization was rejected")]
    Denied,
    #[error("the local UI session limit is reached")]
    Busy,
    #[error("the local UI server is unavailable")]
    Unavailable,
}

struct Credential(Zeroizing<[u8; TOKEN_BYTES]>);

impl Credential {
    fn new() -> Result<Self, AuthFault> {
        let mut bytes = Zeroizing::new([0; TOKEN_BYTES]);
        getrandom::fill(bytes.as_mut()).map_err(|_| AuthFault::Unavailable)?;
        Ok(Self(bytes))
    }

    fn from_encoded(value: &str) -> Result<Self, AuthFault> {
        if value.len() != ENCODED_BYTES {
            return Err(AuthFault::Denied);
        }
        let mut decoded = Zeroizing::new([0; TOKEN_BYTES + 1]);
        let length = URL_SAFE_NO_PAD
            .decode_slice(value, decoded.as_mut())
            .map_err(|_| AuthFault::Denied)?;
        if length != TOKEN_BYTES {
            return Err(AuthFault::Denied);
        }
        let mut bytes = Zeroizing::new([0; TOKEN_BYTES]);
        bytes.copy_from_slice(&decoded[..TOKEN_BYTES]);
        Ok(Self(bytes))
    }

    fn matches(&self, other: &Self) -> bool {
        bool::from(self.0.as_ref().ct_eq(other.0.as_ref()))
    }

    fn encoded(&self) -> Zeroizing<String> {
        Zeroizing::new(URL_SAFE_NO_PAD.encode(self.0.as_ref()))
    }
}

pub struct LaunchCode(Zeroizing<String>);

impl LaunchCode {
    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub(crate) fn from_wire(code: String) -> Self {
        Self(Zeroizing::new(code))
    }
}

impl fmt::Debug for LaunchCode {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("LaunchCode([redacted])")
    }
}

pub struct SessionToken(Zeroizing<String>);

impl SessionToken {
    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub(crate) fn from_wire(token: String) -> Self {
        Self(Zeroizing::new(token))
    }
}

impl fmt::Debug for SessionToken {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("SessionToken([redacted])")
    }
}

/// The two permitted origins are distinct browser security principals.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum UiOrigin {
    Loopback,
    Localhost,
}

pub trait SessionIssuer {
    fn issue_launch_code(&mut self) -> Result<LaunchCode, AuthFault>;
    fn exchange(&mut self, code: LaunchCode, origin: UiOrigin) -> Result<SessionToken, AuthFault>;
}

struct PendingLaunch {
    code: Credential,
    issued_at: Instant,
}

struct Session {
    token: Credential,
    origin: UiOrigin,
    inactive_since: Instant,
    active: Option<ActorSession>,
}

#[derive(Default)]
pub(crate) struct Sessions {
    pending: Vec<PendingLaunch>,
    tokens: Vec<Session>,
}

impl SessionIssuer for Sessions {
    fn issue_launch_code(&mut self) -> Result<LaunchCode, AuthFault> {
        self.issue_at(Instant::now())
    }

    fn exchange(&mut self, code: LaunchCode, origin: UiOrigin) -> Result<SessionToken, AuthFault> {
        self.exchange_at(code, origin, Instant::now())
    }
}

impl Sessions {
    fn prune(&mut self, now: Instant) {
        self.pending
            .retain(|entry| now.saturating_duration_since(entry.issued_at) < LAUNCH_TTL);
        self.tokens.retain(|entry| {
            entry.active.is_some()
                || now.saturating_duration_since(entry.inactive_since) < SESSION_IDLE_TTL
        });
    }

    fn credential(&self) -> Result<Credential, AuthFault> {
        let candidate = Credential::new()?;
        // Never allow an outstanding value to reappear in either credential role.
        if self
            .pending
            .iter()
            .any(|entry| entry.code.matches(&candidate))
            || self
                .tokens
                .iter()
                .any(|entry| entry.token.matches(&candidate))
        {
            return Err(AuthFault::Unavailable);
        }
        Ok(candidate)
    }

    fn issue_at(&mut self, now: Instant) -> Result<LaunchCode, AuthFault> {
        self.prune(now);
        if self.pending.len() >= MAX_LAUNCH_CODES {
            return Err(AuthFault::Busy);
        }
        let code = self.credential()?;
        let encoded = code.encoded();
        self.pending.push(PendingLaunch {
            code,
            issued_at: now,
        });
        Ok(LaunchCode(encoded))
    }

    fn exchange_at(
        &mut self,
        code: LaunchCode,
        origin: UiOrigin,
        now: Instant,
    ) -> Result<SessionToken, AuthFault> {
        self.prune(now);
        let supplied = Credential::from_encoded(code.as_str())?;
        let position = self
            .pending
            .iter()
            .position(|entry| entry.code.matches(&supplied))
            .ok_or(AuthFault::Denied)?;
        if self.tokens.len() >= MAX_SESSIONS {
            let Some(dormant) = self.tokens.iter().position(|entry| entry.active.is_none()) else {
                return Err(AuthFault::Busy);
            };
            self.tokens.remove(dormant);
        }
        let token = self.credential()?;
        self.pending.swap_remove(position);
        let encoded = token.encoded();
        self.tokens.push(Session {
            token,
            origin,
            inactive_since: now,
            active: None,
        });
        Ok(SessionToken(encoded))
    }

    pub(crate) fn claim(
        &mut self,
        token: SessionToken,
        origin: UiOrigin,
        id: ActorSession,
        now: Instant,
    ) -> Result<(), AuthFault> {
        self.prune(now);
        let supplied = Credential::from_encoded(token.as_str())?;
        let active = self
            .tokens
            .iter()
            .filter(|entry| entry.active.is_some())
            .count();
        let entry = self
            .tokens
            .iter_mut()
            .find(|entry| entry.token.matches(&supplied))
            .ok_or(AuthFault::Denied)?;
        if entry.active.is_some() || entry.origin != origin {
            return Err(AuthFault::Denied);
        }
        if active >= MAX_CONNECTIONS {
            return Err(AuthFault::Busy);
        }
        entry.active = Some(id);
        Ok(())
    }

    pub(crate) fn release(&mut self, id: ActorSession, now: Instant) {
        if let Some(entry) = self
            .tokens
            .iter_mut()
            .find(|entry| entry.active == Some(id))
        {
            entry.active = None;
            entry.inactive_since = now;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fl_rpc::UiSessionId;

    #[test]
    fn launch_and_inactive_session_deadlines_are_exclusive() {
        let now = Instant::now();
        let mut store = Sessions::default();
        let expired = store.issue_at(now).unwrap();
        assert_eq!(
            store
                .exchange_at(expired, UiOrigin::Loopback, now + LAUNCH_TTL)
                .unwrap_err(),
            AuthFault::Denied
        );
        let live = store.issue_at(now).unwrap();
        let token = store.exchange_at(live, UiOrigin::Loopback, now).unwrap();
        assert_eq!(
            store.claim(
                token,
                UiOrigin::Loopback,
                UiSessionId(1),
                now + SESSION_IDLE_TTL
            ),
            Err(AuthFault::Denied)
        );
    }

    #[test]
    fn repeated_claim_does_not_replace_the_connection() {
        let now = Instant::now();
        let mut store = Sessions::default();
        let launch = store.issue_at(now).unwrap();
        let token = store.exchange_at(launch, UiOrigin::Loopback, now).unwrap();
        let copy = || SessionToken::from_wire(token.as_str().to_owned());
        store
            .claim(copy(), UiOrigin::Loopback, UiSessionId(1), now)
            .unwrap();
        assert_eq!(
            store.claim(copy(), UiOrigin::Loopback, UiSessionId(2), now),
            Err(AuthFault::Denied)
        );
        store.release(UiSessionId(1), now);
        store
            .claim(copy(), UiOrigin::Loopback, UiSessionId(3), now)
            .unwrap();
    }
}
