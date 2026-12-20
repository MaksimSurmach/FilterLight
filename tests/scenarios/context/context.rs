mod context {
    use fl_domain::diagnostics::Severity;
    use fl_domain::ids::{Game, Generation, SessionId};
    use fl_domain::pipeline::Fact;
    use fl_domain::time::MonoTime;
    use fl_engine::context::*;
    use std::num::NonZeroU32;
    use std::time::{Duration, UNIX_EPOCH};

    const POE1_TOWN: &str = include_str!("../../fixtures/context/poe1-town.txt");
    const POE1_HIDEOUT: &str = include_str!("../../fixtures/context/poe1-hideout.txt");
    const POE1_DEATH: &str = include_str!("../../fixtures/context/poe1-death.txt");
    const POE2_TOWN: &str = include_str!("../../fixtures/context/poe2-town.txt");
    const POE2_HIDEOUT: &str = include_str!("../../fixtures/context/poe2-hideout.txt");

    const OURS: &str = "Fixture-FilterLight.filter";
    const OTHER: &str = "Other Fixture.filter";
    const OLDER: &str = "Older.filter";

    fn source(game: Game, generation: u64) -> ContextSource {
        ContextSource {
            game,
            generation: Generation(generation),
            session: SessionId {
                pid: NonZeroU32::new(4242).unwrap(),
                process_start_time: UNIX_EPOCH,
            },
        }
    }

    fn line(body: &str) -> String {
        format!("2026/12/20 12:00:00 42 abcdef12 [INFO Client 4242] {body}")
    }

    fn time(ms: u64) -> MonoTime {
        MonoTime(Duration::from_millis(ms))
    }

    fn ini<'a>(selection: &'a str, loaded: &'a str) -> IniObservation<'a> {
        IniObservation {
            item_filter: Some(selection),
            item_filter_loaded_successfully: Some(loaded),
        }
    }

    fn monitor(game: Game, started_at: u64) -> FilterMonitor {
        FilterMonitor::new(
            game,
            GeneratedFilterId::parse(OURS).unwrap(),
            time(started_at),
        )
    }

    #[test]
    fn zone_change_updates_session_snapshot() {
        let source = source(Game::Poe1, 1);
        let mut session = SessionContext::new(source);
        let now = UNIX_EPOCH + Duration::from_secs(30);
        assert_eq!(
            session.observe_line(source, POE1_TOWN.trim_end(), now),
            ContextUpdate::ZoneChanged
        );
        let snapshot = session.snapshot();
        assert_eq!(snapshot.updated_at, Some(now));
        assert_eq!(
            snapshot.game_context.zone,
            Fact::Known("Lioneye's Watch".to_owned())
        );
        assert_eq!(snapshot.game_context.is_town, Fact::Known(true));
        assert_eq!(snapshot.zone_confidence, Confidence::High);
    }

    #[test]
    fn town_and_hideout_are_distinct() {
        for (game, town, hideout) in [
            (Game::Poe1, POE1_TOWN, POE1_HIDEOUT),
            (Game::Poe2, POE2_TOWN, POE2_HIDEOUT),
        ] {
            let source = source(game, 1);
            let mut session = SessionContext::new(source);
            assert_eq!(
                session.observe_line(source, town.trim_end(), UNIX_EPOCH),
                ContextUpdate::ZoneChanged
            );
            assert_eq!(session.snapshot().game_context.is_town, Fact::Known(true));
            assert_eq!(
                session.snapshot().game_context.is_hideout,
                Fact::Known(false)
            );
            assert_eq!(
                session.observe_line(source, hideout.trim_end(), UNIX_EPOCH),
                ContextUpdate::ZoneChanged
            );
            assert_eq!(session.snapshot().game_context.is_town, Fact::Known(false));
            assert_eq!(
                session.snapshot().game_context.is_hideout,
                Fact::Known(true)
            );
        }
    }

    #[test]
    fn unknown_zone_does_not_imply_not_town() {
        let source = source(Game::Poe1, 1);
        let mut session = SessionContext::new(source);
        session.observe_line(source, POE1_TOWN.trim_end(), UNIX_EPOCH);
        assert_eq!(
            session.observe_line(
                source,
                &line(": You have entered Uncharted Hideout Road."),
                UNIX_EPOCH
            ),
            ContextUpdate::ZoneChanged
        );
        assert_eq!(
            session.snapshot().game_context.zone,
            Fact::Known("Uncharted Hideout Road".to_owned())
        );
        assert_eq!(session.snapshot().game_context.is_town, Fact::Unknown);
        assert_eq!(session.snapshot().game_context.is_hideout, Fact::Unknown);
        assert_eq!(session.snapshot().town_confidence(), Confidence::Unknown);
        assert_eq!(session.snapshot().hideout_confidence(), Confidence::Unknown);
        assert_eq!(session.snapshot().zone_confidence, Confidence::High);
    }

    #[test]
    fn scene_ui_and_unknown_scene_have_distinct_handling() {
        let source = source(Game::Poe2, 1);
        let mut session = SessionContext::new(source);
        assert_eq!(
            session.observe_line(source, POE2_TOWN.trim_end(), UNIX_EPOCH),
            ContextUpdate::ZoneChanged
        );
        assert_eq!(session.snapshot().town_confidence(), Confidence::Low);
        assert_eq!(
            session.observe_line(source, &line("[SCENE] Set Source [Atlas]"), UNIX_EPOCH),
            ContextUpdate::Ignored
        );
        assert_eq!(session.snapshot().game_context.is_town, Fact::Known(true));
        assert_eq!(
            session.observe_line(
                source,
                &line("[SCENE] Set Source [Unverified Scene]"),
                UNIX_EPOCH
            ),
            ContextUpdate::Updated
        );
        assert_eq!(session.snapshot().game_context.zone, Fact::Unknown);
        assert_eq!(session.snapshot().game_context.is_town, Fact::Unknown);
    }

    #[test]
    fn matching_scene_and_system_entry_raise_one_zone_change() {
        let source = source(Game::Poe2, 1);
        let mut session = SessionContext::new(source);
        assert_eq!(
            session.observe_line(source, POE2_TOWN.trim_end(), UNIX_EPOCH),
            ContextUpdate::ZoneChanged
        );
        assert_eq!(
            session.observe_line(
                source,
                &line(": You have entered Clearfell Encampment."),
                UNIX_EPOCH
            ),
            ContextUpdate::Updated
        );
        assert_eq!(
            session.observe_line(source, POE2_TOWN.trim_end(), UNIX_EPOCH),
            ContextUpdate::Updated
        );
        assert_eq!(session.snapshot().town_confidence(), Confidence::High);
    }

    #[test]
    fn chat_containing_death_text_is_ignored() {
        let source = source(Game::Poe1, 1);
        let mut session = SessionContext::new(source);
        for body in [
            "@From FixtureFriend: : FixtureExile has been slain.",
            "#FixtureFriend: FixtureExile has been slain.",
            "%FixtureFriend: [SCENE] Set Source [Clearfell Encampment]",
            "FixtureNpc: You have entered Lioneye's Watch.",
            ": FixtureExile (Level 90) has been slain.",
            ": FixtureExile wurde getötet.",
        ] {
            assert_eq!(
                session.observe_line(source, &line(body), UNIX_EPOCH),
                ContextUpdate::Ignored
            );
        }
        assert_eq!(session.snapshot(), &ContextSnapshot::default());
    }

    #[test]
    fn death_uses_the_supplied_observation_time_without_carrying_a_name() {
        let source = source(Game::Poe1, 1);
        let mut session = SessionContext::new(source);
        let now = UNIX_EPOCH + Duration::from_secs(42);
        assert_eq!(
            session.observe_line(source, POE1_DEATH.trim_end(), now),
            ContextUpdate::Death
        );
        assert_eq!(session.snapshot().last_death, Fact::Known(now));
        assert_eq!(session.snapshot().death_confidence(), Confidence::High);
    }

    #[test]
    fn only_a_current_verified_process_lifetime_can_update_context() {
        let first = source(Game::Poe1, 1);
        let mut session = SessionContext::new(first);
        let reused = ContextSource {
            session: SessionId {
                process_start_time: UNIX_EPOCH + Duration::from_secs(1),
                ..first.session
            },
            ..first
        };
        assert_eq!(
            session.observe_line(reused, POE1_TOWN.trim_end(), UNIX_EPOCH),
            ContextUpdate::Ignored
        );
        let foreign = POE1_TOWN.replace("Client 4242", "Client 4343");
        assert_eq!(
            session.observe_line(first, foreign.trim_end(), UNIX_EPOCH),
            ContextUpdate::Ignored
        );
        assert_eq!(
            session.observe_line(source(Game::Poe2, 1), POE1_TOWN.trim_end(), UNIX_EPOCH),
            ContextUpdate::Ignored
        );
        assert_eq!(session.snapshot(), &ContextSnapshot::default());
    }

    #[test]
    fn a_discontinuity_resets_facts_and_rejects_late_evidence() {
        let first = source(Game::Poe1, 1);
        let next = source(Game::Poe1, 2);
        let mut session = SessionContext::new(first);
        session.observe_line(first, POE1_TOWN.trim_end(), UNIX_EPOCH);
        session.observe_line(first, POE1_DEATH.trim_end(), UNIX_EPOCH);
        assert!(session.reset(next));
        assert_eq!(session.snapshot(), &ContextSnapshot::default());
        assert_eq!(
            session.observe_line(first, POE1_DEATH.trim_end(), UNIX_EPOCH),
            ContextUpdate::Ignored
        );
        assert_eq!(
            session.observe_line(next, POE1_HIDEOUT.trim_end(), UNIX_EPOCH),
            ContextUpdate::ZoneChanged
        );
        assert!(!session.reset(first));
        assert!(!session.reset(next));
        assert_eq!(
            session.snapshot().game_context.is_hideout,
            Fact::Known(true)
        );
    }

    #[test]
    fn malformed_or_oversized_records_are_ignored() {
        let input = POE1_TOWN.trim_end();
        for invalid in [
            ": You have entered Lioneye's Watch.".to_owned(),
            input.replace("[INFO", "[WARN"),
            input.replace("Client 4242", "Client +4242"),
            input.replace("Client 4242", "Client 0"),
            input.replace("12:00:00", "12:00"),
            line(": You have entered A.[INFO Client 4242]"),
            line(&format!(": You have entered {}.", "x".repeat(65536))),
        ] {
            assert!(parse_line(Game::Poe1, &invalid).is_none());
        }
        let crlf_record = format!("{input}\r");
        assert!(parse_line(Game::Poe1, &crlf_record).is_some());
    }

    #[test]
    fn selected_and_loaded_keys_agree() {
        let expected = GeneratedFilterId::parse(OURS).unwrap();
        assert_eq!(
            evaluate_filter(Game::Poe1, ini(OURS, OURS), &expected).selection,
            FilterSelection::Ours
        );
        let mut monitor = monitor(Game::Poe1, 1000);
        let initial = monitor.observe(ini(OURS, OURS), time(1000));
        assert_eq!(initial.evidence.selection, FilterSelection::Unknown);
        assert_eq!(
            monitor
                .observe(ini(OURS, OURS), time(1499))
                .evidence
                .selection,
            FilterSelection::Unknown
        );
        let stable = monitor.observe(ini(OURS, OURS), time(1500));
        assert_eq!(stable.evidence.selection, FilterSelection::Ours);
        assert_eq!(stable.evidence.loaded, FilterSelection::Ours);
        assert_eq!(stable.problem, ProblemTransition::Unchanged);
    }

    #[test]
    fn mismatch_needs_stability_and_ten_seconds_after_session_start() {
        let mut monitor = monitor(Game::Poe1, 200);
        let other = ini(OTHER, OTHER);
        assert_eq!(
            monitor.observe(other, time(9000)).problem,
            ProblemTransition::Unchanged
        );
        assert_eq!(
            monitor.observe(other, time(10199)).evidence.selection,
            FilterSelection::Other
        );
        assert_eq!(
            monitor.observe(other, time(10199)).problem,
            ProblemTransition::Unchanged
        );
        assert_eq!(
            monitor.observe(other, time(10200)).problem,
            ProblemTransition::Raised(ContextProblem::FilterNotSelected)
        );
        assert_eq!(
            monitor.observe(other, time(10600)).problem,
            ProblemTransition::Unchanged
        );
    }

    #[test]
    fn different_other_filenames_restart_debounce() {
        let mut monitor = monitor(Game::Poe1, 0);
        monitor.observe(ini(OTHER, OTHER), time(10000));
        assert_eq!(
            monitor.observe(ini(OLDER, OLDER), time(10500)).problem,
            ProblemTransition::Unchanged
        );
        assert_eq!(
            monitor.observe(ini(OLDER, OLDER), time(10999)).problem,
            ProblemTransition::Unchanged
        );
        assert_eq!(
            monitor.observe(ini(OLDER, OLDER), time(11000)).problem,
            ProblemTransition::Raised(ContextProblem::FilterNotSelected)
        );
    }

    #[test]
    fn empty_ini_does_not_raise_mismatch() {
        let mut monitor = monitor(Game::Poe1, 0);
        monitor.observe(ini(OTHER, OTHER), time(10000));
        assert_eq!(
            monitor
                .observe(IniObservation::default(), time(10500))
                .problem,
            ProblemTransition::Unchanged
        );
        assert_eq!(monitor.evidence().selection, FilterSelection::Unknown);
        monitor.observe(ini(OTHER, OTHER), time(11000));
        assert_eq!(
            monitor.observe(ini("", ""), time(11500)).problem,
            ProblemTransition::Unchanged
        );
        assert_eq!(monitor.evidence().loaded, FilterSelection::Unknown);
    }

    #[test]
    fn failed_load_resolves_after_correct_keys() {
        let mut monitor = monitor(Game::Poe1, 0);
        monitor.observe(ini(OURS, OLDER), time(10000));
        assert_eq!(
            monitor.observe(ini(OURS, OLDER), time(10500)).problem,
            ProblemTransition::Raised(ContextProblem::FilterLoadFailed)
        );
        let unknown = monitor.observe(IniObservation::default(), time(10600));
        assert_eq!(unknown.evidence.loaded, FilterSelection::Unknown);
        assert_eq!(unknown.problem, ProblemTransition::Unchanged);
        monitor.observe(ini(OURS, OURS), time(10700));
        assert_eq!(
            monitor.observe(ini(OURS, OURS), time(11199)).problem,
            ProblemTransition::Unchanged
        );
        assert_eq!(
            monitor.observe(ini(OURS, OURS), time(11200)).problem,
            ProblemTransition::Resolved(ContextProblem::FilterLoadFailed)
        );
    }

    #[test]
    fn stable_selection_resolves_its_own_problem_without_loaded_evidence() {
        let mut monitor = monitor(Game::Poe1, 0);
        monitor.observe(ini(OTHER, OTHER), time(10000));
        assert_eq!(
            monitor.observe(ini(OTHER, OTHER), time(10500)).problem,
            ProblemTransition::Raised(ContextProblem::FilterNotSelected)
        );
        let selected = IniObservation {
            item_filter: Some(OURS),
            item_filter_loaded_successfully: None,
        };
        monitor.observe(selected, time(11000));
        let update = monitor.observe(selected, time(11500));
        assert_eq!(update.evidence.loaded, FilterSelection::Unknown);
        assert_eq!(
            update.problem,
            ProblemTransition::Resolved(ContextProblem::FilterNotSelected)
        );
    }

    #[test]
    fn a_new_value_at_the_same_core_time_invalidates_the_candidate() {
        let mut monitor = monitor(Game::Poe1, 0);
        monitor.observe(ini(OTHER, OTHER), time(10000));
        monitor.observe(ini(OLDER, OLDER), time(10000));
        assert_eq!(
            monitor.observe(ini(OTHER, OTHER), time(10500)).problem,
            ProblemTransition::Unchanged
        );
    }

    #[test]
    fn a_frozen_snapshot_retains_the_original_zone() {
        let source = source(Game::Poe1, 1);
        let mut session = SessionContext::new(source);
        session.observe_line(source, POE1_TOWN.trim_end(), UNIX_EPOCH);
        let snapshot = session.snapshot().clone();
        session.observe_line(source, POE1_HIDEOUT.trim_end(), UNIX_EPOCH);
        assert_eq!(snapshot.game_context.is_town, Fact::Known(true));
        assert_eq!(session.snapshot().game_context.is_town, Fact::Known(false));
    }

    #[test]
    fn a_stable_load_failure_replaces_a_stable_selection_mismatch() {
        let mut monitor = monitor(Game::Poe1, 0);
        monitor.observe(ini(OTHER, OTHER), time(10000));
        assert_eq!(
            monitor.observe(ini(OTHER, OTHER), time(10500)).problem,
            ProblemTransition::Raised(ContextProblem::FilterNotSelected)
        );
        monitor.observe(ini(OURS, OTHER), time(11000));
        assert_eq!(
            monitor.observe(ini(OURS, OTHER), time(11500)).problem,
            ProblemTransition::Replaced {
                resolved: ContextProblem::FilterNotSelected,
                raised: ContextProblem::FilterLoadFailed,
            }
        );
    }

    #[test]
    fn confirmed_sound_open_remains_visible_despite_mismatch() {
        let mut monitor = monitor(Game::Poe1, 0);
        monitor.record_verified_sound_open();
        monitor.observe(ini(OTHER, OLDER), time(10000));
        let stable = monitor.observe(ini(OTHER, OLDER), time(10500));
        assert_eq!(
            stable.problem,
            ProblemTransition::Raised(ContextProblem::FilterNotSelected)
        );
        assert_eq!(stable.evidence.observed_our_sound, Fact::Known(true));
        assert_eq!(stable.evidence.selection, FilterSelection::Other);
    }

    #[test]
    fn unverified_ini_representations_are_unknown() {
        let expected = GeneratedFilterId::parse(OURS).unwrap();
        for value in [
            "",
            "None",
            "fixture-filterlight.filter",
            "OnlineFilters/Fixture-FilterLight.filter",
            "\"Fixture-FilterLight.filter\"",
            "C:\\Example\\Fixture-FilterLight.filter",
            "https://example.invalid/fixture.filter",
        ] {
            let evidence = evaluate_filter(Game::Poe1, ini(value, value), &expected);
            assert_eq!(evidence.selection, FilterSelection::Unknown, "{value}");
            assert_eq!(evidence.loaded, FilterSelection::Unknown, "{value}");
        }
        let oversized = format!("{}.filter", "x".repeat(65536));
        let evidence = evaluate_filter(Game::Poe1, ini(&oversized, &oversized), &expected);
        assert_eq!(evidence.selection, FilterSelection::Unknown);
        assert!(GeneratedFilterId::parse(&oversized).is_err());
    }

    #[test]
    fn poe2_save_identifies_selection_but_cannot_prove_load() {
        let name = "Sample A.filter";
        let expected = GeneratedFilterId::parse(name).unwrap();
        for value in ["None", "", "OnlineFilters/Sample A.filter"] {
            assert_eq!(
                evaluate_filter(Game::Poe2, ini(value, value), &expected),
                FilterEvidence::default()
            );
        }
        let mut monitor = monitor(Game::Poe2, 0);
        monitor.observe(ini(name, name), time(10000));
        let other = monitor.observe(ini(name, name), time(10500));
        assert_eq!(other.evidence.selection, FilterSelection::Other);
        assert_eq!(other.evidence.loaded, FilterSelection::Unknown);
        assert_eq!(
            other.problem,
            ProblemTransition::Raised(ContextProblem::FilterNotSelected)
        );
        monitor.observe(ini(OURS, OTHER), time(11000));
        let ours = monitor.observe(ini(OURS, OTHER), time(11500));
        assert_eq!(ours.evidence.selection, FilterSelection::Ours);
        assert_eq!(ours.evidence.loaded, FilterSelection::Unknown);
        assert_eq!(
            ours.problem,
            ProblemTransition::Resolved(ContextProblem::FilterNotSelected)
        );
        assert_eq!(
            monitor
                .observe(ini(OURS, OURS), time(12000))
                .evidence
                .loaded,
            FilterSelection::Unknown
        );
    }

    #[test]
    fn only_persistent_context_loss_reports_a_warning() {
        for state in [
            ContextAvailability::Disabled,
            ContextAvailability::Available,
            ContextAvailability::TransientLoss,
        ] {
            assert_eq!(state.problem(), None);
        }
        let loss = ContextAvailability::PersistentLoss.problem().unwrap();
        assert_eq!(loss.code().0, "source.context_unknown");
        assert_eq!(loss.severity(), Severity::Warning);
        for (issue, code) in [
            (ContextProblem::FilterNotSelected, "filter.not_selected"),
            (ContextProblem::FilterLoadFailed, "filter.load_failed"),
        ] {
            assert_eq!(issue.code().0, code);
            assert_eq!(issue.severity(), Severity::Error);
        }
    }
}
