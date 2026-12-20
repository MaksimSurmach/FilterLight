use super::*;

fn supported() -> EnvironmentFacts {
    EnvironmentFacts {
        windows_supported: true,
        cloud_library: true,
        driver_running: true,
        driver_disabled: false,
        ntfs: true,
        outside_sync_roots: true,
        sound_access: true,
        game_access: true,
        ..Default::default()
    }
}

#[test]
fn cloudfiles_success_avoids_fallback() {
    let mut f = supported();
    assert_eq!(select_detector(&f), DetectorDecision::ProbeCloud);
    f.cloud = Probe::Detected;
    assert_eq!(select_detector(&f), DetectorDecision::Cloud);
}

#[test]
fn failed_cloudfiles_selects_oplock_and_recovery_clears_condition() {
    let mut f = supported();
    f.driver_running = false;
    assert_eq!(select_detector(&f), DetectorDecision::ProbeOplock);
    f.oplock = Probe::Detected;
    assert_eq!(
        select_detector(&f),
        DetectorDecision::Oplock {
            reason: "service_unavailable",
            remedy: "recheck"
        }
    );
    assert_eq!(
        select_detector(&f).problem(),
        Some("source.fallback_oplock")
    );
    f.driver_running = true;
    f.cloud = Probe::Detected;
    assert_eq!(select_detector(&f).problem(), None);
    assert_eq!(select_detector(&f), DetectorDecision::Cloud);
}

#[test]
fn both_detectors_failed_raise_critical() {
    let mut f = supported();
    f.cloud = Probe::Failed;
    f.oplock = Probe::Failed;
    assert_eq!(select_detector(&f).problem(), Some("source.no_detector"));
}

fn ms(n: u64) -> MonoTime {
    MonoTime(Duration::from_millis(n))
}
fn classifier() -> ProbeClassifier<u8> {
    ProbeClassifier::new(["a", "b", "c", "d"].map(String::from))
}
fn open(name: &str, payload: u8) -> OpenFact<u8> {
    OpenFact {
        file: name.into(),
        origin: Origin::Oplock {
            access: None,
            share: None,
        },
        payload,
    }
}

#[test]
fn partial_filter_burst_is_not_full_probe() {
    let mut state = classifier();
    for (n, name) in ["a", "b", "c"].iter().enumerate() {
        assert!(state.classify_open(ms(0), open(name, n as u8)).is_empty());
    }
    assert!(state.advance(ms(49)).is_empty());
    assert_eq!(state.classify_open(ms(50), open("d", 3)), [0, 1, 2]);
    assert_eq!(state.advance(ms(100)), [3]);
}

#[test]
fn a_single_sound_is_never_a_timing_probe() {
    let mut state = ProbeClassifier::new(["a".into()]);
    assert_eq!(state.classify_open(ms(0), open("a", 9)), [9]);
    assert_eq!(state.deadline(), None);
}

#[test]
fn full_probe_and_self_test_are_suppressed() {
    let mut state = classifier();
    for name in ["a", "b", "c", "d"] {
        assert!(state.classify_open(ms(1), open(name, 1)).is_empty());
    }
    assert_eq!(state.deadline(), None);
    assert!(
        state
            .classify_open(
                ms(60),
                OpenFact {
                    origin: Origin::SelfTest,
                    ..open("a", 2)
                }
            )
            .is_empty()
    );
    assert!(state.advance(ms(120)).is_empty());
}

#[test]
fn flags_and_cloud_bypass_window() {
    for origin in [
        Origin::Cloud,
        Origin::Oplock {
            access: Some(1),
            share: Some(1),
        },
        Origin::Oplock {
            access: None,
            share: Some(3),
        },
    ] {
        let mut state = classifier();
        assert_eq!(
            state.classify_open(
                ms(4),
                OpenFact {
                    origin,
                    ..open("a", 1)
                }
            ),
            [1]
        );
        assert_eq!(state.deadline(), None);
    }
    assert!(
        classifier()
            .classify_open(
                ms(0),
                OpenFact {
                    origin: Origin::Oplock {
                        access: Some(0x80),
                        share: Some(1)
                    },
                    ..open("b", 2)
                }
            )
            .is_empty()
    );
}
