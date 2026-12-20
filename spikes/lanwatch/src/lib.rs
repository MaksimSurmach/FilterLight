//! Replays synthetic service fields against the discovery provider boundary.

use std::{net::IpAddr, num::NonZeroU16};

use fl_discovery::contracts::{
    Cancellation, Discoverer, DiscoveryCapabilities, DiscoveryError, DiscoveryFuture,
    DiscoveryProtocol, DiscoveryRequest, InterfaceId, MonoTime, Observation, ObservationSink,
    ServiceEvidence,
};

const MAX_FIELD_BYTES: usize = 255;

pub struct Advertisement<'a> {
    pub interface: InterfaceId,
    pub protocol: DiscoveryProtocol,
    pub service_type: &'a str,
    pub address: &'a str,
    pub port: u16,
    pub uuid: Option<&'a str>,
    pub version: Option<&'a str>,
}

impl Advertisement<'_> {
    fn evidence(&self) -> Option<ServiceEvidence> {
        if self.service_type.is_empty()
            || [Some(self.service_type), self.uuid, self.version]
                .into_iter()
                .flatten()
                .any(|value| value.len() > MAX_FIELD_BYTES)
        {
            return None;
        }

        if self.protocol == DiscoveryProtocol::Mdns {
            if self
                .service_type
                .eq_ignore_ascii_case("_home-assistant._tcp.local.")
            {
                return Some(ServiceEvidence::HomeAssistant {
                    uuid: self.uuid.map(str::to_owned),
                    version: self.version.map(str::to_owned),
                });
            }

            if self.service_type.eq_ignore_ascii_case("_mqtt._tcp.local.") {
                return Some(ServiceEvidence::Mqtt);
            }
        }

        Some(ServiceEvidence::Unmatched {
            service_type: self.service_type.to_owned(),
        })
    }

    fn observe(&self, request: &DiscoveryRequest) -> Option<Observation> {
        if !request.interfaces.contains(&self.interface) {
            return None;
        }

        Some(Observation {
            scan_id: request.scan_id,
            network_generation: request.network_generation,
            interface: self.interface,
            protocol: self.protocol,
            address: self.address.parse::<IpAddr>().ok()?,
            port: NonZeroU16::new(self.port)?,
            evidence: self.evidence()?,
        })
    }
}

/// A finite fixture source with an injected clock and a simulated permission
/// result. It exercises the boundary with decoded data held in memory.
pub struct ReplayDiscoverer<'a> {
    pub advertisements: &'a [Advertisement<'a>],
    pub now: &'a (dyn Fn() -> MonoTime + Sync),
    pub permission_denied: bool,
}

impl Discoverer for ReplayDiscoverer<'_> {
    fn capabilities(&self) -> DiscoveryCapabilities {
        DiscoveryCapabilities {
            protocols: &[DiscoveryProtocol::Mdns, DiscoveryProtocol::Ssdp],
            interface_scoped: true,
        }
    }

    fn start<'a>(
        &'a self,
        request: DiscoveryRequest,
        sink: &'a mut dyn ObservationSink,
        cancel: &'a dyn Cancellation,
    ) -> DiscoveryFuture<'a> {
        Box::pin(async move {
            if request.interfaces.is_empty() {
                return Err(DiscoveryError::InterfaceUnavailable);
            }
            if self.permission_denied {
                return Err(DiscoveryError::PermissionDenied);
            }

            let check_active = || {
                if cancel.is_cancelled() {
                    return Err(DiscoveryError::Cancelled);
                }
                if (self.now)() >= request.deadline {
                    return Err(DiscoveryError::DeadlineElapsed);
                }
                Ok(())
            };

            for advertisement in self.advertisements {
                check_active()?;
                if let Some(observation) = advertisement.observe(&request) {
                    // The sink owns queue capacity and may drop new evidence.
                    sink.try_emit(observation);
                }
            }
            check_active()
        })
    }
}

#[cfg(test)]
mod tests;
