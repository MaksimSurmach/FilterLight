use std::{
    sync::atomic::{AtomicU64, Ordering::Relaxed},
    task::{Context, Poll, Waker},
};

use fl_discovery::contracts::{DiscoveryResult, ScanId};

use super::*;

struct ScanState {
    scan: AtomicU64,
    generation: AtomicU64,
    active_scan: ScanId,
    time: AtomicU64,
}

impl ScanState {
    fn new() -> Self {
        Self {
            scan: AtomicU64::new(1),
            generation: AtomicU64::new(8),
            active_scan: ScanId(1),
            time: AtomicU64::new(0),
        }
    }

    fn request(&self) -> DiscoveryRequest {
        DiscoveryRequest {
            scan_id: self.active_scan,
            network_generation: 8,
            interfaces: vec![InterfaceId(5), InterfaceId(6)],
            deadline: MonoTime(10),
        }
    }

    fn now(&self) -> MonoTime {
        MonoTime(self.time.load(Relaxed))
    }
}

impl Cancellation for ScanState {
    fn is_cancelled(&self) -> bool {
        self.active_scan != ScanId(self.scan.load(Relaxed))
    }
}

struct Queue<'a> {
    state: &'a ScanState,
    entries: Vec<Observation>,
    capacity: usize,
}

impl ObservationSink for Queue<'_> {
    fn try_emit(&mut self, observation: Observation) -> bool {
        if self.state.is_cancelled()
            || observation.scan_id != self.state.active_scan
            || observation.network_generation != self.state.generation.load(Relaxed)
            || self.entries.len() >= self.capacity
        {
            return false;
        }
        self.entries.push(observation);
        true
    }
}

fn advertisement(interface: u64, service_type: &str) -> Advertisement<'_> {
    Advertisement {
        interface: InterfaceId(interface),
        protocol: DiscoveryProtocol::Mdns,
        service_type,
        address: "192.0.2.10",
        port: 8123,
        uuid: Some("55b20cf6-58f8-4ed1-9988-38ae8bd84462"),
        version: Some("2026.12.0"),
    }
}

fn run(
    state: &ScanState,
    fixtures: &[Advertisement<'_>],
    request: DiscoveryRequest,
    sink: &mut dyn ObservationSink,
    permission_denied: bool,
) -> DiscoveryResult {
    let now = || state.now();
    let provider = ReplayDiscoverer {
        advertisements: fixtures,
        now: &now,
        permission_denied,
    };
    let mut discovery = provider.start(request, sink, state);
    match discovery
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(result) => result,
        Poll::Pending => panic!("Fixture replay must complete on the first poll"),
    }
}

#[test]
fn controlled_services_produce_normalized_evidence() {
    let state = ScanState::new();
    let mut queue = Queue {
        state: &state,
        entries: Vec::new(),
        capacity: 4,
    };
    let ha = advertisement(5, "_home-assistant._tcp.local.");
    let mqtt = Advertisement {
        port: 1883,
        uuid: None,
        version: None,
        ..advertisement(5, "_mqtt._tcp.local.")
    };
    let ssdp = Advertisement {
        protocol: DiscoveryProtocol::Ssdp,
        port: 8000,
        uuid: None,
        version: None,
        ..advertisement(6, "urn:schemas-upnp-org:device:MediaRenderer:1")
    };
    assert_eq!(
        run(
            &state,
            &[ha, mqtt, ssdp],
            state.request(),
            &mut queue,
            false
        ),
        Ok(())
    );
    assert_eq!(queue.entries.len(), 3);
    let ha = &queue.entries[0];
    assert_eq!(ha.address, IpAddr::from([192, 0, 2, 10]));
    assert_eq!(ha.port.get(), 8123);
    assert_eq!(ha.scan_id, ScanId(1));
    assert_eq!(ha.network_generation, 8);
    assert_eq!(
        ha.evidence,
        ServiceEvidence::HomeAssistant {
            uuid: Some("55b20cf6-58f8-4ed1-9988-38ae8bd84462".into()),
            version: Some("2026.12.0".into()),
        }
    );
    assert_eq!(queue.entries[1].evidence, ServiceEvidence::Mqtt);
    assert_eq!(
        queue.entries[2].evidence,
        ServiceEvidence::Unmatched {
            service_type: "urn:schemas-upnp-org:device:MediaRenderer:1".into(),
        }
    );
}

#[test]
fn malformed_decoded_fields_are_rejected_and_queue_capacity_is_respected() {
    let state = ScanState::new();
    let mut queue = Queue {
        state: &state,
        entries: Vec::new(),
        capacity: 1,
    };
    let oversized = "a".repeat(256);
    let fixtures = [
        Advertisement {
            version: Some(&oversized),
            ..advertisement(5, "_home-assistant._tcp.local.")
        },
        Advertisement {
            address: "invalid",
            ..advertisement(5, "_mqtt._tcp.local.")
        },
        Advertisement {
            port: 0,
            ..advertisement(5, "_mqtt._tcp.local.")
        },
        advertisement(5, "_mqtt._tcp.local."),
        advertisement(6, "_home-assistant._tcp.local."),
    ];
    assert_eq!(
        run(&state, &fixtures, state.request(), &mut queue, false),
        Ok(())
    );
    assert_eq!(queue.entries.len(), 1);
    assert_eq!(queue.entries[0].evidence, ServiceEvidence::Mqtt);
}

#[test]
fn identical_addresses_remain_scoped_by_selected_interface() {
    let state = ScanState::new();
    let mut queue = Queue {
        state: &state,
        entries: Vec::new(),
        capacity: 4,
    };
    let fixtures = [5, 6, 9].map(|interface| advertisement(interface, "_mqtt._tcp.local."));
    assert_eq!(
        run(&state, &fixtures, state.request(), &mut queue, false),
        Ok(())
    );
    assert_eq!(queue.entries.len(), 2);
    assert_eq!(queue.entries[0].address, queue.entries[1].address);
    assert_eq!(queue.entries[0].interface, InterfaceId(5));
    assert_eq!(queue.entries[1].interface, InterfaceId(6));
}

#[test]
fn cancellation_and_stale_generation_discard_late_evidence() {
    let state = ScanState::new();
    let mut queue = Queue {
        state: &state,
        entries: Vec::new(),
        capacity: 4,
    };
    let advertised = advertisement(5, "_mqtt._tcp.local.");
    let late = advertised.observe(&state.request()).expect("valid fixture");
    state.generation.store(9, Relaxed);
    assert!(!queue.try_emit(late.clone()));

    state.generation.store(8, Relaxed);
    state.scan.store(2, Relaxed);
    assert!(!queue.try_emit(late));
    assert_eq!(
        run(&state, &[advertised], state.request(), &mut queue, false),
        Err(DiscoveryError::Cancelled)
    );
    assert!(queue.entries.is_empty());
}

#[test]
fn deadline_and_permission_refusal_emit_no_evidence() {
    let state = ScanState::new();
    let mut queue = Queue {
        state: &state,
        entries: Vec::new(),
        capacity: 4,
    };
    let fixtures = [advertisement(5, "_mqtt._tcp.local.")];
    assert_eq!(
        run(&state, &fixtures, state.request(), &mut queue, true),
        Err(DiscoveryError::PermissionDenied)
    );
    state.time.store(10, Relaxed);
    assert_eq!(
        run(&state, &fixtures, state.request(), &mut queue, false),
        Err(DiscoveryError::DeadlineElapsed)
    );
    assert!(queue.entries.is_empty());
}
