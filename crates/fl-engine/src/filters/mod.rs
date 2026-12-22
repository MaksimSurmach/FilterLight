//! Inspect a local filter snapshot and build deterministic edits for a separate output file.

mod coverage;
mod document;
mod generation;
mod paths;
mod suggestions;

pub use coverage::CoverageScan;
pub use document::{BlockKind, FilterBlock, FilterDocument, inspect_filter};
pub use fl_contracts::generated::FilterBinding;
pub use generation::{
    CustomSoundSource, Edit, FilterDestination, GenerationPlan, SoundInput, SoundManifest,
    SoundPreference, SoundPreparation, plan_generation,
};
pub(crate) use suggestions::first_scope_overlap;
pub use suggestions::{FilterSuggestion, SelectorKind};

use fl_domain::diagnostics::{ProblemCode, SafeParam, SafeParams, Severity};
use sha2::{Digest, Sha256};

pub const DEFAULT_FILTER_TEMPLATE: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../filters/minimal.filter"
));

pub const FILTER_INVALID: (ProblemCode, Severity) =
    (ProblemCode("filter.invalid"), Severity::Error);
pub const FILTER_BINDING_AMBIGUOUS: (ProblemCode, Severity) =
    (ProblemCode("filter.binding_ambiguous"), Severity::Error);
pub const FILTER_SOURCE_CHANGED: (ProblemCode, Severity) =
    (ProblemCode("filter.source_changed"), Severity::Warning);

#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
pub enum UnsupportedSound {
    #[error("more than one alert directive in the selected block")]
    MultipleDirectives,
    #[error("more than one custom sound file in the selected block")]
    RandomizedFiles,
    #[error("unsupported alert directive in the selected block")]
    Directive,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
pub enum FilterFault {
    #[error("filter is not valid UTF-8")]
    Encoding,
    #[error("filter has no selectable blocks")]
    NoBlocks,
    #[error("invalid filter structure at line {line}")]
    Structure { line: usize },
    #[error("invalid alert directive at line {line}")]
    Alert { line: usize },
    #[error("{reason} starting at line {line}")]
    Unsupported {
        line: usize,
        reason: UnsupportedSound,
    },
    #[error("a filter filename is unsafe")]
    FilterName,
    #[error("the generated filename would overwrite the source")]
    OutputCollision,
    #[error("the event name is unsafe or collides with another event filename")]
    EventName,
    #[error("an owned sound directory or input sound reference is unsafe")]
    SoundPath,
    #[error("the selected block has no original sound file")]
    OriginalUnavailable,
    #[error("the selected block or event sound is ambiguous")]
    BindingAmbiguous,
    #[error("the source filter no longer matches an inspected revision or selected block")]
    SourceChanged,
    #[error("the selected rule copies exceed the specialization size limit")]
    SpecializationTooLarge,
}

impl FilterFault {
    /// Application diagnostic data contains neither the source line nor any file path.
    pub fn problem(&self) -> (ProblemCode, Severity, SafeParams) {
        let ((code, severity), reason) = match *self {
            Self::BindingAmbiguous => (FILTER_BINDING_AMBIGUOUS, None),
            Self::SourceChanged => (FILTER_SOURCE_CHANGED, None),
            Self::Encoding | Self::Structure { .. } | Self::NoBlocks => {
                (FILTER_INVALID, Some("filter_structure"))
            }
            Self::Alert { .. } => (FILTER_INVALID, Some("alert_syntax")),
            Self::Unsupported { reason, .. } => (
                FILTER_INVALID,
                Some(match reason {
                    UnsupportedSound::MultipleDirectives => "multiple_alerts",
                    UnsupportedSound::RandomizedFiles => "randomized_alert",
                    UnsupportedSound::Directive => "unsupported_alert",
                }),
            ),
            Self::FilterName => (FILTER_INVALID, Some("filter_name")),
            Self::OutputCollision => (FILTER_INVALID, Some("output_collision")),
            Self::EventName => (FILTER_INVALID, Some("event_name")),
            Self::SoundPath => (FILTER_INVALID, Some("sound_path")),
            Self::OriginalUnavailable => (FILTER_INVALID, Some("no_original_sound")),
            Self::SpecializationTooLarge => (FILTER_INVALID, Some("specialization_too_large")),
        };
        let details = reason.map_or_else(SafeParams::new, |value| {
            SafeParams::from([("reason".into(), SafeParam::Text(value.into()))])
        });
        (code, severity, details)
    }
}

/// Content checksum for a filter or a staged sound upload.
pub fn digest(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

#[cfg(test)]
mod tests;
