use super::notify;
use fl_contracts::generated::FilterSoundMode;
use fl_domain::{
    host::{HostCommand, HostCompletion, HostFault, HostReply, ProcessFacts, SubmitFault},
    ids::{EventId, Game, OperationId, SessionId},
    time::MonoTime,
};
use fl_engine::{sessions::*, sources::detector_policy::*};
use fl_rpc::bootstrap::{Fault, Result, flag, number, text};
use fl_runtime::{application::ContextCommand, host_dispatch::Outbox};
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
    classifier: ProbeClassifier<Candidate>,
}
pub(super) struct Sources {
    decisions: BTreeMap<Game, &'static str>,
    fallback: BTreeMap<Game, Value>,
    active: BTreeMap<Game, Active>,
    diagnostics: BTreeMap<Game, BTreeSet<&'static str>>,
    configured: BTreeMap<Game, Vec<String>>,
    sessions: Sessions<Candidate>,
    next: u64,
}

impl Default for Sources {
    fn default() -> Self {
        Self {
            decisions: BTreeMap::new(),
            fallback: BTreeMap::new(),
            active: BTreeMap::new(),
            diagnostics: BTreeMap::new(),
            configured: BTreeMap::new(),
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
pub(super) fn ini(p: &Value) -> Result<fl_engine::context::IniObservation<'_>> {
    let settings = p["settings"].as_object().ok_or(Fault::Invalid)?;
    let value = |key: &str| {
        settings
            .get(key)
            .map(|v| v.as_str().ok_or(Fault::Invalid))
            .transpose()
    };
    Ok(fl_engine::context::IniObservation {
        item_filter: value("itemFilter")?,
        item_filter_loaded_successfully: value("itemFilterLoadedSuccessfully")?,
    })
}
fn pid(v: &Value) -> Result<NonZeroU32> {
    v.as_u64()
        .and_then(|n| u32::try_from(n).ok())
        .and_then(NonZeroU32::new)
        .ok_or(Fault::Invalid)
}
fn instant(v: &Value) -> Result<SystemTime> {
    fl_runtime::application::parse_utc(v.as_str().ok_or(Fault::Invalid)?).ok_or(Fault::Invalid)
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
    pub(super) fn foreground_fullscreen(&self, value: &Value) -> Result<bool> {
        if value.is_null() {
            return Ok(false);
        }
        if !value.as_object().is_some_and(|fields| fields.len() == 3) {
            return Err(Fault::Invalid);
        }
        let pid = pid(&value["pid"])?;
        let started = instant(&value["processStartTime"])?;
        let fullscreen = flag(value, "fullscreen")?;
        Ok(fullscreen
            && self
                .sessions
                .session(pid)
                .is_some_and(|session| session.id.process_start_time == started))
    }

    /// Stop accepting old opens on the commit boundary, before the Windows
    /// worker has a chance to retire its old detector and issue a new report.
    pub fn invalidate_changes(&mut self, old: &Value, next: &Value) {
        for (game, key) in [(Game::Poe1, "poe1"), (Game::Poe2, "poe2")] {
            if ["games", "sources", "filters", "sounds"]
                .iter()
                .any(|section| old[*section][key] != next[*section][key])
            {
                self.active.remove(&game);
                self.decisions.remove(&game);
                self.fallback.remove(&game);
                self.diagnostics.remove(&game);
            }
        }
    }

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

    pub fn session_active(&self, session: VerifiedSession) -> bool {
        self.sessions.session(session.id.pid) == Some(session)
    }

    pub fn diagnostics(&self) -> impl Iterator<Item = &'static str> + '_ {
        self.diagnostics.values().flatten().copied()
    }
    pub fn issues(&self) -> impl Iterator<Item = (Game, &'static str)> + '_ {
        self.diagnostics
            .iter()
            .flat_map(|(g, codes)| codes.iter().map(move |code| (*g, *code)))
    }

    pub fn project(&self, view: &mut Value, document: &Value) {
        if let Some(problems) = view["problems"].as_array_mut() {
            for entry in problems {
                if entry["code"] == "source.fallback_oplock"
                    && let Ok(g) = game(&entry["subject"])
                    && let Some(details) = self.fallback.get(&g)
                {
                    entry["details"] = details.clone();
                }
            }
        }
        if let Some(sources) = view["sources"].as_array_mut() {
            sources.retain_mut(|source| {
                let Ok(g) = game(source) else {
                    return false;
                };
                let Some(name) = source["game"].as_str() else {
                    return false;
                };
                if document["games"][name]["enabled"] != true {
                    return false;
                }
                let off = document["sources"][name]["filterSound"]["mode"] == "off";
                let detector = self.active.get(&g).map_or("none", |a| a.detector.as_str());
                source["detector"] = json!(detector);
                if off {
                    source["health"]["state"] = json!("Disabled");
                } else if detector == "none" && self.decisions.contains_key(&g) {
                    source["health"]["state"] = json!("Unavailable");
                } else if self
                    .diagnostics
                    .get(&g)
                    .is_some_and(|codes| codes.contains("source.fallback_oplock"))
                    && source["health"]["state"] == "Healthy"
                {
                    source["health"]["state"] = json!("Degraded");
                }
                true
            });
        }
    }
    pub fn context<'a>(&self, p: &'a Value) -> Result<ContextCommand<'a>> {
        if p["kind"] == "iniObservation" {
            return Ok(ContextCommand::Ini(game(p)?, ini(p)?));
        }
        let session = self.confirmed(p)?;
        let source = fl_engine::context::ContextSource {
            game: session.game,
            session: session.id,
            generation: fl_domain::ids::Generation(fl_rpc::bootstrap::number(
                p,
                "sourceGeneration",
            )?),
        };
        if p["kind"] == "contextReset" {
            Ok(ContextCommand::Reset(source))
        } else {
            let at = p.get("observedAt").map(instant).transpose()?;
            let lines = p["lines"]
                .as_array()
                .ok_or(Fault::Invalid)?
                .iter()
                .map(|l| l.as_str().ok_or(Fault::Invalid))
                .collect::<Result<Vec<_>>>()?;
            Ok(ContextCommand::Lines {
                source,
                lines,
                observed_at: at,
            })
        }
    }

    pub fn context_recovered(&mut self, g: Game) {
        if let Some(issues) = self.diagnostics.get_mut(&g) {
            issues.retain(|code| {
                !code.starts_with("source.clientlog.") && *code != "source.context_unknown"
            });
        }
    }
    pub fn fault(&mut self, p: &Value) -> Result<()> {
        let g = game(p)?;
        let generation = number(p, "sourceGeneration")?;
        if p["source"] != "clientlog"
            && self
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
        let requested = match &document["sources"][text(p, "game")?]["filterSound"]["mode"] {
            Value::Null => FilterSoundMode::Auto,
            value => serde_json::from_value(value.clone()).map_err(|_| Fault::Invalid)?,
        };
        let facts = EnvironmentFacts {
            windows_supported: flag(p, "windowsSupported")?,
            cloud_library: flag(p, "cloudLibrary")?,
            driver_running: flag(p, "driverRunning")?,
            driver_disabled: flag(p, "driverDisabled")?,
            ntfs: flag(p, "ntfs")?,
            cloud_volume_unsupported: p.get("cloudVolumeUnsupported") == Some(&Value::Bool(true)),
            outside_sync_roots: flag(p, "outsideSyncRoots")?,
            sound_access: flag(p, "soundAccess")?,
            game_access: flag(p, "gameAccess")?,
            cloud: probe(&p["cloud"])?,
            oplock: probe(&p["oplock"])?,
        };
        let (choice, problem) = configured_detector(&requested, facts);
        let mode = match choice {
            DetectorDecision::ProbeCloud => "probeCloud",
            DetectorDecision::ProbeOplock => "probeOplock",
            DetectorDecision::Cloud => "cloudfiles",
            DetectorDecision::Oplock { .. } => "oplock",
            DetectorDecision::Unavailable => "unavailable",
        };
        // A folder survey must not disarm a live source or publish provisional problems.
        if p.get("survey") == Some(&Value::Bool(true)) {
            return Ok(json!({"decision":mode}));
        }
        self.decisions.insert(g, mode);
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
            && matches!(requested, FilterSoundMode::Auto)
        {
            result["parameters"] = json!({"reason":reason,"remedy":remedy});
            self.fallback.insert(g, result["parameters"].clone());
        }
        Ok(result)
    }

    pub fn status(&mut self, p: &Value, document: &Value) -> Result<Vec<SessionEffect<Candidate>>> {
        let g = game(p)?;
        let name = text(p, "game")?;
        let running = flag(p, "running")?;
        if !running {
            self.active.remove(&g);
            if p.get("executables").is_none() {
                return Ok(Vec::new());
            }
        }
        let detector = if running {
            text(p, "detector")?
        } else {
            "none"
        };
        if running
            && (!matches!(detector, "cloudfiles" | "oplock")
                || self.decisions.get(&g).copied() != Some(detector)
                || document["games"][name]["enabled"] != true
                || document["sources"][name]["filterSound"]["mode"] == "off")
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
        let mut configured = self.configured.clone();
        configured.insert(g, paths);
        let confirmed = ConfirmedExecutables::new(
            configured
                .iter()
                .flat_map(|(key, paths)| paths.iter().map(move |v| (*key, v.as_str()))),
        )
        .map_err(|_| Fault::Invalid)?;
        if !running {
            self.configured = configured;
            return Ok(self.sessions.reconfigure(confirmed));
        }
        let files = strings("fileIds")?;
        let allowed: BTreeSet<_> = document["filters"][name]["bindings"]
            .as_array()
            .ok_or(Fault::Invalid)?
            .iter()
            .filter_map(|b| b["eventName"].as_str())
            .collect();
        if configured[&g].is_empty() {
            return Err(Fault::Invalid);
        }
        if files.is_empty() || files.iter().map(String::as_str).collect::<BTreeSet<_>>() != allowed
        {
            self.active.remove(&g);
            self.diagnostics
                .entry(g)
                .or_default()
                .insert("filter.source_changed");
            return Err(Fault::StaleGeneration);
        }
        let generation = number(p, "sourceGeneration")?;
        if let Some(issues) = self.diagnostics.get_mut(&g) {
            // A successful probe alone cannot establish that the replacement is armed.
            issues.remove("host.capability_missing");
            issues.remove("filter.source_changed");
            // First setup can report no published generation between saving
            // the bindings and arming the new copy. Its files now match.
            issues.remove("filter.publish_failed");
            issues.remove("sound.restore_failed");
        }
        self.configured = configured;
        self.active.insert(
            g,
            Active {
                generation,
                detector: detector.into(),
                classifier: ProbeClassifier::new(files),
            },
        );
        Ok(self.sessions.reconfigure(confirmed))
    }

    fn confirmed(&self, p: &Value) -> Result<VerifiedSession> {
        let id = &p["sessionId"];
        let session = self
            .sessions
            .session(pid(&id["pid"])?)
            .ok_or(Fault::Unavailable)?;
        if session.game != game(p)?
            || session.id.process_start_time != instant(&id["processStartTime"])?
        {
            return Err(Fault::Invalid);
        }
        Ok(session)
    }
    pub fn snapshot_sessions(&self, p: &Value) -> Vec<Value> {
        p["processes"].as_array().into_iter().flatten().filter_map(|item|{
            let s=self.sessions.session(pid(&item["pid"]).ok()?)?;
            let game=match s.game{Game::Poe1=>"poe1",Game::Poe2=>"poe2"};
            Some(json!({"game":game,"sessionId":{"pid":s.id.pid.get(),"processStartTime":fl_runtime::application::stamp(s.id.process_start_time)}}))
        }).collect()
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
