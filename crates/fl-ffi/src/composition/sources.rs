use super::notify;
use fl_domain::{
    host::{HostCommand, HostCompletion, HostFault, HostReply, ProcessFacts, SubmitFault},
    ids::{EventId, Game, OperationId, SessionId},
    time::MonoTime,
};
use fl_engine::{sessions::*, sources::detector_policy::*};
use fl_rpc::bootstrap::{Fault, Result, flag, number, text};
use fl_runtime::host_dispatch::Outbox;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    num::NonZeroU32,
    time::SystemTime,
};

pub(super) struct Candidate {
    generation: u64,
    pub seq: u64,
    pub id: EventId,
    pub received: MonoTime,
    pub event: String,
    origin: Option<SourceOrigin>,
    game: Game,
}
struct Active {
    generation: u64,
    detector: String,
    paths: Vec<String>,
    classifier: ProbeClassifier<Candidate>,
}
pub(super) struct Sources {
    decisions: BTreeMap<Game, &'static str>,
    active: BTreeMap<Game, Active>,
    diagnostics: BTreeMap<Game, BTreeSet<&'static str>>,
    sessions: Sessions<Candidate>,
    next: u64,
}

impl Default for Sources {
    fn default() -> Self {
        Self {
            decisions: BTreeMap::new(),
            active: BTreeMap::new(),
            diagnostics: BTreeMap::new(),
            sessions: Sessions::new(ConfirmedExecutables::default()),
            next: 0,
        }
    }
}
fn game(p: &Value) -> Result<Game> {
    match text(p, "game")? {
        "poe1" => Ok(Game::Poe1),
        "poe2" => Ok(Game::Poe2),
        _ => Err(Fault::Invalid),
    }
}
fn pid(v: &Value) -> Result<NonZeroU32> {
    v.as_u64()
        .and_then(|n| u32::try_from(n).ok())
        .and_then(NonZeroU32::new)
        .ok_or(Fault::Invalid)
}
fn instant(v: &Value) -> Result<SystemTime> {
    humantime::parse_rfc3339(v.as_str().ok_or(Fault::Invalid)?).map_err(|_| Fault::Invalid)
}
fn process(p: &Value) -> Result<ProcessFacts> {
    Ok(ProcessFacts {
        session: SessionId {
            pid: pid(&p["pid"])?,
            process_start_time: instant(&p["processStartTime"])?,
        },
        executable_path: text(p, "exePath")?.to_owned(),
    })
}
fn probe(v: &Value) -> Result<Probe> {
    match v.as_str() {
        Some("pending") => Ok(Probe::Pending),
        Some("failed") => Ok(Probe::Failed),
        Some("detected") => Ok(Probe::Detected),
        _ => Err(Fault::Invalid),
    }
}

impl Sources {
    pub fn deadline(&self) -> Option<MonoTime> {
        self.active
            .values()
            .filter_map(|a| a.classifier.deadline())
            .chain(self.sessions.next_deadline())
            .min()
    }

    pub fn current(&self, candidate: &Candidate) -> bool {
        self.active
            .get(&candidate.game)
            .is_some_and(|active| active.generation == candidate.generation)
    }

    pub fn diagnostics(&self) -> impl Iterator<Item = &'static str> + '_ {
        self.diagnostics.values().flatten().copied()
    }
    pub fn fault(&mut self, p: &Value) -> Result<()> {
        let g = game(p)?;
        let generation = number(p, "sourceGeneration")?;
        if self
            .active
            .get(&g)
            .is_some_and(|a| a.generation != generation)
        {
            return Err(Fault::Invalid);
        }
        let code = text(p, "code")?;
        // Never project arbitrary host text or exception details into snapshots.
        let safe = [
            "host.capability_missing",
            "filter.publish_failed",
            "filter.invalid",
            "filter.binding_ambiguous",
            "filter.source_changed",
            "sound.restore_failed",
            "sound.invalid_audio",
            "sound.too_long_for_reliable_detection",
            "source.cloudfiles.root_missing",
            "source.cloudfiles.callback_failed",
            "source.oplock.rearm_delayed",
            "source.oplock.worker_stalled",
            "source.oplock.cancel_pending",
            "source.process_watcher_failed",
            "source.no_detector",
            "source.clientlog.missing",
            "source.clientlog.invalid_line",
            "source.clientlog.line_too_long",
            "source.context_unknown",
        ]
        .into_iter()
        .find(|c| *c == code)
        .ok_or(Fault::Invalid)?;
        self.diagnostics.entry(g).or_default().insert(safe);
        Ok(())
    }
    pub fn environment(&mut self, p: &Value, document: &Value) -> Result<Value> {
        let g = game(p)?;
        let requested = document["sources"][text(p, "game")?]["filterSound"]["mode"]
            .as_str()
            .unwrap_or("auto");
        let facts = EnvironmentFacts {
            windows_supported: flag(p, "windowsSupported")?,
            cloud_library: flag(p, "cloudLibrary")?,
            driver_running: flag(p, "driverRunning")?,
            driver_disabled: flag(p, "driverDisabled")?,
            ntfs: flag(p, "ntfs")?,
            outside_sync_roots: flag(p, "outsideSyncRoots")?,
            sound_access: flag(p, "soundAccess")?,
            game_access: flag(p, "gameAccess")?,
            cloud: probe(&p["cloud"])?,
            oplock: probe(&p["oplock"])?,
        };
        let choice = match requested {
            "off" => DetectorDecision::Unavailable,
            "oplock" => select_detector(&EnvironmentFacts {
                cloud: Probe::Failed,
                ..facts
            }),
            "cloudfiles" => select_detector(&EnvironmentFacts {
                oplock: Probe::Failed,
                ..facts
            }),
            _ => select_detector(&facts),
        };
        let mode = match choice {
            DetectorDecision::ProbeCloud => "probeCloud",
            DetectorDecision::ProbeOplock => "probeOplock",
            DetectorDecision::Cloud => "cloudfiles",
            DetectorDecision::Oplock { .. } => "oplock",
            DetectorDecision::Unavailable => "unavailable",
        };
        self.decisions.insert(g, mode);
        let problem = if requested == "off" || (requested == "oplock" && mode == "oplock") {
            None
        } else {
            choice.problem()
        };
        if !matches!(
            choice,
            DetectorDecision::ProbeCloud | DetectorDecision::ProbeOplock
        ) {
            let issues = self.diagnostics.entry(g).or_default();
            issues.remove("source.no_detector");
            issues.remove("source.fallback_oplock");
            issues.extend(problem);
        }
        let mut result = json!({"decision":mode,"problem":problem});
        if let DetectorDecision::Oplock { reason, remedy } = choice
            && requested == "auto"
        {
            result["parameters"] = json!({"reason":reason,"remedy":remedy});
        }
        Ok(result)
    }

    pub fn status(&mut self, p: &Value, document: &Value) -> Result<()> {
        let g = game(p)?;
        let name = text(p, "game")?;
        if !flag(p, "running")? {
            self.active.remove(&g);
            return Ok(());
        }
        let detector = text(p, "detector")?;
        if !matches!(detector, "cloudfiles" | "oplock")
            || self.decisions.get(&g).copied() != Some(detector)
            || document["games"][name]["enabled"] != true
            || document["sources"][name]["filterSound"]["mode"] == "off"
        {
            return Err(Fault::Invalid);
        }
        let strings = |key: &str| {
            p[key]
                .as_array()
                .ok_or(Fault::Invalid)?
                .iter()
                .map(|v| {
                    v.as_str()
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned)
                        .ok_or(Fault::Invalid)
                })
                .collect::<Result<Vec<_>>>()
        };
        let paths = strings("executables")?;
        let files = strings("fileIds")?;
        let allowed: BTreeSet<_> = document["filters"][name]["bindings"]
            .as_array()
            .ok_or(Fault::Invalid)?
            .iter()
            .filter_map(|b| b["eventName"].as_str())
            .collect();
        if paths.is_empty()
            || files.is_empty()
            || files.iter().map(String::as_str).collect::<BTreeSet<_>>() != allowed
        {
            return Err(Fault::Invalid);
        }
        let confirmed = ConfirmedExecutables::new(
            self.active
                .iter()
                .filter(|(k, _)| **k != g)
                .flat_map(|(key, a)| a.paths.iter().map(move |v| (*key, v.as_str())))
                .chain(paths.iter().map(|v| (g, v.as_str()))),
        )
        .map_err(|_| Fault::Invalid)?;
        self.active.insert(
            g,
            Active {
                generation: number(p, "sourceGeneration")?,
                detector: detector.into(),
                paths,
                classifier: ProbeClassifier::new(files),
            },
        );
        self.sessions = Sessions::new(confirmed);
        Ok(())
    }

    pub fn processes(
        &mut self,
        method: &str,
        p: &Value,
        now: MonoTime,
        utc: SystemTime,
    ) -> Result<Vec<SessionEffect<Candidate>>> {
        Ok(match method {
            "process.snapshot" => self.sessions.reconcile(ProcessSnapshot {
                started_at: instant(&p["startedAt"])?,
                processes: p["processes"]
                    .as_array()
                    .ok_or(Fault::Invalid)?
                    .iter()
                    .map(process)
                    .collect::<Result<_>>()?,
                uninspected_pids: p["uninspected"]
                    .as_array()
                    .ok_or(Fault::Invalid)?
                    .iter()
                    .map(pid)
                    .collect::<Result<_>>()?,
            }),
            "process.failed" => self.sessions.watcher_failed(),
            "process.complete" => self.sessions.complete_lookup(
                HostCompletion {
                    id: OperationId(number(p, "operationId")?),
                    result: if p["process"].is_null() {
                        Err(HostFault::Missing)
                    } else {
                        Ok(HostReply::Process(process(&p["process"])?))
                    },
                },
                now,
                utc,
            ),
            _ => return Err(Fault::Unknown),
        })
    }

    pub fn observe(
        &mut self,
        seq: u64,
        id: EventId,
        received: MonoTime,
        p: &Value,
    ) -> Result<Vec<Candidate>> {
        if p["kind"] != "fileOpen" {
            return Ok(vec![]);
        }
        let game = game(p)?;
        let active = self.active.get_mut(&game).ok_or(Fault::Unavailable)?;
        if number(p, "sourceGeneration")? != active.generation || p["detector"] != active.detector {
            return Err(Fault::Invalid);
        }
        let o = &p["origin"];
        let (origin, detector) = if active.detector == "cloudfiles" {
            (
                Origin::Cloud,
                OpenOrigin::CloudFiles {
                    pid: o.get("pid").map(pid).transpose()?,
                    process_start_time: o.get("processStartTime").map(instant).transpose()?,
                    executable_path: o["exePath"].as_str().map(str::to_owned),
                },
            )
        } else {
            (
                Origin::Oplock {
                    access: o["accessMode"].as_u64().map(|n| n as u32),
                    share: o["shareMode"].as_u64().and_then(|n| u16::try_from(n).ok()),
                },
                OpenOrigin::Oplock,
            )
        };
        let event = text(p, "fileId")?.to_owned();
        let payload = Candidate {
            generation: active.generation,
            seq,
            id,
            received,
            event: event.clone(),
            game,
            origin: Some(SourceOrigin {
                game,
                observed_at: p.get("observedAt").map(instant).transpose()?,
                detector,
            }),
        };
        Ok(active.classifier.classify_open(
            received,
            OpenFact {
                file: event,
                origin,
                payload,
            },
        ))
    }

    pub fn verify(
        &mut self,
        mut c: Candidate,
        now: MonoTime,
        out: &Outbox,
    ) -> Vec<SessionEffect<Candidate>> {
        let Some(origin) = c.origin.take() else {
            return vec![];
        };
        self.sessions.verify_origin(origin, c, now, |request| {
            let HostCommand::LookupProcess(pid) = request.command else {
                return Err(SubmitFault::Unavailable);
            };
            self.next = self.next.checked_add(1).ok_or(SubmitFault::Unavailable)?;
            notify(
                out,
                "process.lookup",
                json!({"operationId":self.next,"pid":pid}),
            )
            .map_err(|_| SubmitFault::Busy)?;
            Ok(OperationId(self.next))
        })
    }
    pub fn tick(&mut self, now: MonoTime, out: &Outbox) -> Vec<SessionEffect<Candidate>> {
        let mut effects = self.sessions.advance(now);
        let ready: Vec<_> = self
            .active
            .values_mut()
            .flat_map(|a| a.classifier.advance(now))
            .collect();
        for candidate in ready {
            effects.extend(self.verify(candidate, now, out));
        }
        effects
    }
}
