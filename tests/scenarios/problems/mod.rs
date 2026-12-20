mod notifications;
mod problems;
mod projection;

use fl_domain::{
    diagnostics::{ProblemCode, Severity, Subject},
    ids::{PipelineId, TargetId},
};
use fl_engine::problems::Observation;
use fl_testkit::VirtualClock;
use std::time::{Duration, UNIX_EPOCH};

fn clock() -> VirtualClock {
    VirtualClock::new(UNIX_EPOCH + Duration::from_secs(60))
}

fn target(index: usize) -> Subject {
    Subject::Target(TargetId(format!("target-{index}")))
}

fn pipeline(index: usize) -> PipelineId {
    PipelineId(format!("pipeline-{index}"))
}

fn target_problem(index: usize, severity: Severity) -> Observation {
    Observation::new((ProblemCode("target.unavailable"), severity), target(index))
}
