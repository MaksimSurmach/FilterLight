use fl_domain::diagnostics::{ProblemCode, Severity};

pub const OVERFLOW: (ProblemCode, Severity) =
    (ProblemCode("core.ingress_overflow"), Severity::Warning);
pub const SATURATION: (ProblemCode, Severity) =
    (ProblemCode("core.control_saturated"), Severity::Error);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Metrics {
    pub dequeued: u64,
    pub accepted: u64,
    pub duplicates: u64,
    pub expired_timers: u64,
    pub id_evictions: u64,
}
