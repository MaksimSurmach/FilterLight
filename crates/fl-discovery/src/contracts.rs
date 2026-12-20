use std::{future::Future, net::IpAddr, num::NonZeroU16, pin::Pin};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ScanId(pub u64);

/// A host-assigned identity, independent of any address on the interface.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct InterfaceId(pub u64);

/// Milliseconds on the monotonic clock shared by the caller and provider.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct MonoTime(pub u64);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DiscoveryProtocol {
    Mdns,
    Ssdp,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DiscoveryCapabilities {
    pub protocols: &'static [DiscoveryProtocol],
    pub interface_scoped: bool,
}

#[derive(Debug)]
pub struct DiscoveryRequest {
    pub scan_id: ScanId,
    pub network_generation: u64,
    pub interfaces: Vec<InterfaceId>,
    pub deadline: MonoTime,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ServiceEvidence {
    HomeAssistant {
        uuid: Option<String>,
        version: Option<String>,
    },
    Mqtt,
    Unmatched {
        service_type: String,
    },
}

/// Service evidence is untrusted. Connection setup verifies device identity separately.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Observation {
    pub scan_id: ScanId,
    pub network_generation: u64,
    pub interface: InterfaceId,
    pub protocol: DiscoveryProtocol,
    pub address: IpAddr,
    pub port: NonZeroU16,
    pub evidence: ServiceEvidence,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DiscoveryError {
    Cancelled,
    DeadlineElapsed,
    InterfaceUnavailable,
    PermissionDenied,
    ProviderFailed,
}

pub type DiscoveryResult = Result<(), DiscoveryError>;
pub type DiscoveryFuture<'a> = Pin<Box<dyn Future<Output = DiscoveryResult> + Send + 'a>>;

pub trait Cancellation: Sync {
    fn is_cancelled(&self) -> bool;
}

pub trait ObservationSink: Send {
    /// Offers evidence without blocking. Returns false if the sink dropped this
    /// observation because it was stale or the bounded queue was full.
    fn try_emit(&mut self, observation: Observation) -> bool;
}

pub trait Discoverer: Send + Sync {
    fn capabilities(&self) -> DiscoveryCapabilities;

    /// A scan is confined to the requested interfaces and ends at its deadline
    /// or on cancellation. The consumer also rejects stale scan and generation
    /// identifiers on observations that race with a stop or network change.
    fn start<'a>(
        &'a self,
        request: DiscoveryRequest,
        sink: &'a mut dyn ObservationSink,
        cancel: &'a dyn Cancellation,
    ) -> DiscoveryFuture<'a>;
}
