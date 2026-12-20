use fl_domain::diagnostics::{ProblemCode, Severity};
use fl_domain::host::{HostCommand, HostCompletion, HostFault, HostReply, ProcessFacts};
use fl_domain::ids::{Game, OperationId, SessionId};
use fl_domain::time::MonoTime;
use fl_engine::sessions::{
    AttributionConfidence, ConfirmedExecutables, ConfirmedPathError, MAX_PENDING_VERIFY,
    OpenOrigin, PendingVerify, ProcessSnapshot, SessionEffect, SessionProblem, Sessions,
    SourceOrigin, VERIFY_TIMEOUT, VerifiedSession, VerifyDecision, VerifyDrop,
};
use std::collections::BTreeSet;
use std::num::NonZeroU32;
use std::time::{Duration, SystemTime};

const POE1: &str = r"C:\Games\PoE\Game.exe";
const POE2: &str = r"D:\Games\PoE2\Game.exe";
const EXPLORER: &str = r"C:\Windows\Explorer.exe";
const UNCONFIRMED: &str = r"C:\Elsewhere\Game.exe";

fn setup() -> Sessions<i32> {
    Sessions::new(ConfirmedExecutables::new([(Game::Poe1, POE1), (Game::Poe2, POE2)]).unwrap())
}

fn mono(ms: u64) -> MonoTime {
    MonoTime(Duration::from_millis(ms))
}

fn wall(ticks: u64) -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_secs(10) + Duration::from_nanos(ticks * 100)
}

fn identity(pid: u32, ticks: u64) -> SessionId {
    SessionId {
        pid: NonZeroU32::new(pid).unwrap(),
        process_start_time: wall(ticks),
    }
}

fn facts(pid: u32, ticks: u64, image: &str) -> ProcessFacts {
    ProcessFacts {
        session: identity(pid, ticks),
        executable_path: image.to_owned(),
    }
}

fn session(pid: u32, ticks: u64) -> VerifiedSession {
    VerifiedSession {
        game: Game::Poe1,
        id: identity(pid, ticks),
    }
}

fn cloud(pid: u32, ticks: Option<u64>, path: Option<&str>, observed: Option<u64>) -> SourceOrigin {
    SourceOrigin {
        game: Game::Poe1,
        observed_at: observed.map(wall),
        detector: OpenOrigin::CloudFiles {
            pid: NonZeroU32::new(pid),
            process_start_time: ticks.map(wall),
            executable_path: path.map(str::to_owned),
        },
    }
}

fn oplock() -> SourceOrigin {
    SourceOrigin {
        game: Game::Poe1,
        observed_at: None,
        detector: OpenOrigin::Oplock,
    }
}

fn dropped(payload: i32, reason: VerifyDrop) -> SessionEffect<i32> {
    SessionEffect::Verification(VerifyDecision::Dropped { payload, reason })
}

fn accepted(
    payload: i32,
    session: VerifiedSession,
    confidence: AttributionConfidence,
) -> SessionEffect<i32> {
    SessionEffect::Verification(VerifyDecision::Accepted {
        payload,
        session,
        confidence,
    })
}

fn reply(id: u64, facts: ProcessFacts) -> HostCompletion {
    HostCompletion {
        id: OperationId(id),
        result: Ok(HostReply::Process(facts)),
    }
}

fn snapshot(started_at: u64, processes: Vec<ProcessFacts>, uninspected: &[u32]) -> ProcessSnapshot {
    ProcessSnapshot {
        started_at: wall(started_at),
        processes,
        uninspected_pids: uninspected
            .iter()
            .map(|&pid| NonZeroU32::new(pid).unwrap())
            .collect::<BTreeSet<_>>(),
    }
}

#[test]
fn sessions_verified_poe_open_creates_event() {
    let mut sessions = setup();
    assert_eq!(
        sessions.observed_start(facts(13, 1, POE1), wall(2)),
        [SessionEffect::Started(session(13, 1))]
    );
    assert_eq!(
        sessions.verify_origin(
            cloud(13, Some(1), Some(POE1), Some(0)),
            101,
            mono(0),
            |_| { panic!("process started after the observation") }
        ),
        [dropped(101, VerifyDrop::StaleProcess)]
    );
    let origin = cloud(13, Some(1), Some(r"\\?\c:\Games\PoE\Game.exe"), Some(3));
    assert_eq!(
        sessions.verify_origin(origin, 101, mono(0), |_| panic!("already verified")),
        [accepted(101, session(13, 1), AttributionConfidence::High)]
    );
}

#[test]
fn sessions_explorer_open_is_rejected() {
    let mut sessions = setup();
    sessions.observed_start(facts(42, 1, POE1), wall(2));
    for path in [EXPLORER, UNCONFIRMED, POE2] {
        assert_eq!(
            sessions.verify_origin(
                cloud(42, Some(1), Some(path), Some(3)),
                102,
                mono(0),
                |_| { panic!("known foreign executable") }
            ),
            [dropped(102, VerifyDrop::ForeignProcess)]
        );
    }

    sessions.verify_origin(cloud(43, None, None, Some(3)), 103, mono(0), |_| {
        Ok(OperationId(1))
    });
    assert_eq!(
        sessions.complete_lookup(reply(1, facts(43, 2, UNCONFIRMED)), mono(1), wall(4)),
        [dropped(103, VerifyDrop::ForeignProcess)]
    );
}

#[test]
fn sessions_oplock_without_session_is_rejected() {
    let mut sessions = setup();
    assert_eq!(
        sessions.verify_origin(oplock(), 103, mono(0), |_| panic!("oplock has no PID")),
        [dropped(103, VerifyDrop::GameNotRunning)]
    );
}

#[test]
fn sessions_oplock_with_two_sessions_is_ambiguous() {
    let mut sessions = setup();
    sessions.observed_start(facts(42, 1, POE1), wall(3));
    sessions.observed_start(facts(43, 2, POE2), wall(3));
    assert_eq!(
        sessions.verify_origin(oplock(), 103, mono(0), |_| panic!("oplock has no PID")),
        [accepted(103, session(42, 1), AttributionConfidence::Low)]
    );
    sessions.observed_start(facts(44, 2, POE1), wall(3));
    assert_eq!(
        sessions.verify_origin(oplock(), 104, mono(1), |_| panic!("oplock has no PID")),
        [dropped(104, VerifyDrop::AmbiguousSession)]
    );
}

#[test]
fn sessions_stale_exit_cannot_remove_reused_pid() {
    let mut sessions = setup();
    sessions.observed_start(facts(10, 1, POE1), wall(1));
    sessions.observed_start(facts(11, 1, POE1), wall(1));
    assert_eq!(
        sessions.observed_start(facts(10, 2, POE1), wall(2)),
        [
            SessionEffect::Ended(session(10, 1)),
            SessionEffect::Started(session(10, 2))
        ]
    );
    assert!(sessions.observed_exit(identity(10, 1)).is_empty());
    assert!(
        sessions
            .observed_start(facts(10, 1, POE1), wall(1))
            .is_empty()
    );
    assert_eq!(sessions.session(identity(10, 2).pid), Some(session(10, 2)));
    assert_eq!(sessions.session(identity(11, 1).pid), Some(session(11, 1)));
}

#[test]
fn sessions_pending_lookup_does_not_block_loop() {
    let mut sessions = setup();
    let deadline = mono(5).after(VERIFY_TIMEOUT);
    let id = OperationId(22);
    assert_eq!(
        sessions.verify_origin(cloud(13, None, Some(POE1), Some(3)), 119, mono(5), |request| {
            assert_eq!(request.deadline, deadline);
            assert!(matches!(request.command, HostCommand::LookupProcess(pid) if pid == identity(13, 1).pid));
            Ok(id)
        }),
        [SessionEffect::Verification(VerifyDecision::Pending(PendingVerify { id, deadline }))]
    );
    sessions.observed_start(facts(43, 2, POE1), wall(4));
    assert_eq!(
        sessions.verify_origin(cloud(43, Some(2), None, Some(5)), 1, mono(6), |_| panic!(
            "cached"
        )),
        [accepted(1, session(43, 2), AttributionConfidence::High)]
    );
    assert_eq!(
        sessions.complete_lookup(reply(22, facts(13, 1, POE1)), mono(204), wall(8)),
        [
            SessionEffect::Started(session(13, 1)),
            accepted(119, session(13, 1), AttributionConfidence::High)
        ]
    );
}

#[test]
fn sessions_late_lookup_is_ignored() {
    for tick in [200, 201] {
        let mut sessions = setup();
        sessions.verify_origin(cloud(9, Some(1), None, Some(2)), 120, mono(0), |_| {
            Ok(OperationId(1))
        });
        assert!(sessions.advance(mono(199)).is_empty());
        assert_eq!(sessions.next_deadline(), Some(mono(200)));
        let result = if tick == 200 {
            sessions.advance(mono(tick))
        } else {
            sessions.complete_lookup(reply(1, facts(9, 1, POE1)), mono(tick), wall(5))
        };
        assert_eq!(result, [dropped(120, VerifyDrop::Timeout)]);
        assert!(
            sessions
                .complete_lookup(reply(1, facts(9, 1, POE1)), mono(202), wall(6))
                .is_empty()
        );
        assert_eq!(sessions.session(identity(9, 1).pid), None);
        assert_eq!(sessions.next_deadline(), None);
    }
}

#[test]
fn sessions_pending_capacity_is_bounded_and_slots_are_reusable() {
    let mut sessions = setup();
    for index in 0..MAX_PENDING_VERIFY {
        sessions.verify_origin(cloud(5, None, None, Some(2)), index as i32, mono(0), |_| {
            Ok(OperationId(index as u64))
        });
    }
    assert_eq!(sessions.pending_count(), 32);
    assert_eq!(
        sessions.verify_origin(cloud(5, None, None, Some(2)), 160, mono(1), |_| panic!(
            "full"
        )),
        [dropped(160, VerifyDrop::Capacity)]
    );
    assert_eq!(
        sessions
            .advance(mono(200))
            .iter()
            .filter(|effect| matches!(
                effect,
                SessionEffect::Verification(VerifyDecision::Dropped {
                    reason: VerifyDrop::Timeout,
                    ..
                })
            ))
            .count(),
        32
    );
    assert!(matches!(
        sessions
            .verify_origin(cloud(5, Some(1), None, Some(2)), 161, mono(200), |_| Ok(
                OperationId(100)
            ))
            .last(),
        Some(SessionEffect::Verification(VerifyDecision::Pending(_)))
    ));
}

#[test]
fn sessions_lookup_cannot_attribute_reused_pid_to_the_open() {
    for expected in [Some(1), None] {
        let mut sessions = setup();
        sessions.verify_origin(
            cloud(9, expected, Some(POE1), Some(1)),
            120,
            mono(0),
            |_| Ok(OperationId(1)),
        );
        assert_eq!(
            sessions.complete_lookup(reply(1, facts(9, 2, POE1)), mono(1), wall(4)),
            [
                SessionEffect::Started(session(9, 2)),
                dropped(120, VerifyDrop::StaleProcess)
            ]
        );
    }
    let mut sessions = setup();
    assert_eq!(
        sessions.verify_origin(cloud(9, None, None, None), 120, mono(0), |_| panic!(
            "no lifetime evidence"
        )),
        [dropped(120, VerifyDrop::ProcessInfoUnavailable)]
    );
}

#[test]
fn sessions_exact_exit_drops_only_its_pending_checks() {
    let mut sessions = setup();
    sessions.observed_start(facts(42, 1, POE1), wall(2));
    sessions.watcher_failed();
    sessions.verify_origin(cloud(42, Some(1), None, Some(3)), 121, mono(0), |_| {
        Ok(OperationId(1))
    });
    sessions.verify_origin(cloud(42, Some(2), None, Some(3)), 122, mono(0), |_| {
        Ok(OperationId(2))
    });
    assert_eq!(
        sessions.observed_exit(identity(42, 1)),
        [
            SessionEffect::Ended(session(42, 1)),
            dropped(121, VerifyDrop::SessionEnded)
        ]
    );
    assert_eq!(sessions.pending_count(), 1);
    assert_eq!(
        sessions.complete_lookup(reply(2, facts(42, 2, POE1)), mono(1), wall(4)),
        [
            SessionEffect::Started(session(42, 2)),
            accepted(122, session(42, 2), AttributionConfidence::High)
        ]
    );
}

#[test]
fn sessions_incomplete_snapshot_preserves_lifetime_and_blocks_pidless_attribution() {
    let mut sessions = setup();
    sessions.reconcile(snapshot(2, vec![facts(31, 1, POE1)], &[]));
    assert!(sessions.reconcile(snapshot(3, vec![], &[31])).is_empty());
    assert_eq!(sessions.session(identity(31, 1).pid), None);
    for started in [4, 5] {
        let unavailable = if started == 4 { vec![32] } else { Vec::new() };
        assert!(
            sessions
                .reconcile(snapshot(started, vec![facts(31, 1, POE1)], &unavailable))
                .is_empty()
        );
        let expected = if unavailable.is_empty() {
            accepted(123, session(31, 1), AttributionConfidence::Low)
        } else {
            dropped(123, VerifyDrop::ProcessInfoUnavailable)
        };
        assert_eq!(
            sessions.verify_origin(oplock(), 123, mono(0), |_| panic!("oplock has no PID")),
            [expected]
        );
    }
    sessions.observed_start(facts(33, 6, POE1), wall(7));
    assert_eq!(
        sessions.reconcile(snapshot(6, vec![], &[])),
        [SessionEffect::Ended(session(31, 1))]
    );
    assert_eq!(sessions.session(identity(33, 6).pid), Some(session(33, 6)));
}

#[test]
fn sessions_watcher_failure_and_persistent_lookup_failure_recover() {
    let mut sessions = setup();
    let watcher = SessionProblem::WatcherFailed;
    let lookup = SessionProblem::ProcessInfoUnavailable(Game::Poe1);
    assert_eq!(
        watcher.diagnostic(),
        (
            ProblemCode("source.process_watcher_failed"),
            Severity::Error
        )
    );
    assert_eq!(
        lookup.diagnostic(),
        (
            ProblemCode("source.process_info_unavailable"),
            Severity::Warning
        )
    );
    assert_eq!(sessions.watcher_failed(), [SessionEffect::Raise(watcher)]);
    assert!(sessions.watcher_failed().is_empty());

    for i in 1..=4 {
        sessions.verify_origin(cloud(9, None, None, Some(2)), 123, mono(0), |_| {
            Ok(OperationId(i))
        });
        let effects = sessions.complete_lookup(
            HostCompletion {
                id: OperationId(i),
                result: Err(HostFault::AccessDenied),
            },
            mono(1),
            wall(3),
        );
        let expected = if i == 3 {
            vec![
                SessionEffect::Raise(lookup),
                dropped(123, VerifyDrop::ProcessInfoUnavailable),
            ]
        } else {
            vec![dropped(123, VerifyDrop::ProcessInfoUnavailable)]
        };
        assert_eq!(effects, expected);
    }
    assert_eq!(
        sessions.reconcile(snapshot(5, vec![facts(9, 1, POE1)], &[])),
        [
            SessionEffect::Resolve(watcher),
            SessionEffect::Resolve(lookup),
            SessionEffect::Started(session(9, 1))
        ]
    );
}

#[test]
fn sessions_normalization_preserves_confirmed_installation_identity() {
    assert!(matches!(
        ConfirmedExecutables::new([(Game::Poe1, POE1), (Game::Poe2, "c:/GAMES/poe/game.EXE")]),
        Err(ConfirmedPathError::AmbiguousPath)
    ));
    for invalid in [
        r"C:Game.exe",
        r"C:\Games\..\Game.exe",
        r"\\.\C:\Game.exe",
        r"C:\Game.exe:str",
    ] {
        assert!(matches!(
            ConfirmedExecutables::new([(Game::Poe1, invalid)]),
            Err(ConfirmedPathError::InvalidPath)
        ));
    }
    let mut sessions = Sessions::<i32>::new(
        ConfirmedExecutables::new([(Game::Poe1, r"\\?\UNC\server\games\Game.exe")]).unwrap(),
    );
    assert_eq!(
        sessions.observed_start(facts(1, 1, r"\\SERVER\games\game.exe"), wall(1)),
        [SessionEffect::Started(session(1, 1))]
    );
    assert!(
        sessions
            .observed_start(facts(1, 1, r"\\server\games\Game.exe"), wall(1))
            .is_empty()
    );
}
