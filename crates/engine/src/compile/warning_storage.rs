//! One bounded warning owner, with an inline, sticky diagnostic-collection failure.
use super::storage::{
    PreparationEntries, PreparationStage, PreparationStorageError, StorageContext,
};
use crate::diagnostics::CompileWarning;
use crate::ir::{GraphIr, IrNodeKind};
use crate::quantities::PreparedBytes;
use crate::report::ResourceField;
use crate::validate::PortDirection;

const STORAGE: StorageContext = StorageContext::new(PreparationStage::Warnings);
fn layout() -> PreparationStorageError {
    PreparationStorageError::Layout {
        stage: PreparationStage::Warnings,
    }
}
fn add(a: usize, b: usize) -> Result<usize, PreparationStorageError> {
    a.checked_add(b).ok_or_else(layout)
}
fn mul(a: usize, b: usize) -> Result<usize, PreparationStorageError> {
    a.checked_mul(b).ok_or_else(layout)
}

/// Capacity of the warning array retained by one compile outcome, excluding inline headers,
/// its failure marker, allocator overhead/RSS and every other compiler/plan owner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct CompilerWarningStorageQuote {
    entries: PreparationEntries,
    backing: PreparedBytes,
}
impl CompilerWarningStorageQuote {
    pub fn for_entries(entries: PreparationEntries) -> Result<Self, PreparationStorageError> {
        Ok(Self {
            entries,
            backing: STORAGE.bytes::<CompileWarning>(entries.get())?,
        })
    }
    /// Count all current warning producers without allocation or DSP, before validation.
    /// Invalid unknown edge targets are not lowered; structural validation handles them.
    pub fn for_graph(ir: &GraphIr) -> Result<Self, PreparationStorageError> {
        let outputs = ir
            .nodes()
            .iter()
            .filter(|node| matches!(node.kind(), IrNodeKind::Output))
            .count();
        let advisory = ResourceField::ALL
            .iter()
            .filter(|field| field.is_advisory())
            .count();
        let internal = usize::from(!ir.declarations().internal_producers.is_empty());
        let mut entries = add(add(ir.scripts().len(), outputs)?, add(advisory, internal)?)?;
        for edge in ir.edges() {
            let Some(target) = ir.node(edge.to().0) else {
                continue;
            };
            let instances = usize::try_from(ir.scope_voice_instances(target.scope()).get())
                .map_err(|_| layout())?;
            let copies = ir.descriptor(target.kind()).map_or(Ok(1), |descriptor| {
                let ports = descriptor
                    .ports
                    .iter()
                    .filter(|port| {
                        port.direction() == PortDirection::Input && port.id() == edge.to().1
                    })
                    .count();
                mul(ports, instances)
            })?;
            // Both compensation prepass and ordinary input resolution can widen. The
            // descriptorless output only needs one of these two conservative copies.
            entries = add(entries, mul(copies, 2)?)?;
            entries = add(
                entries,
                usize::from(matches!(target.kind(), IrNodeKind::FeedbackDelay)),
            )?;
        }
        Self::for_entries(PreparationEntries::new(entries))
    }
    pub const fn construction_backing_bound(self) -> PreparedBytes {
        self.backing
    }
    pub const fn retained_backing_bound(self) -> PreparedBytes {
        self.backing
    }
}

/// Emission records failures in the production owner rather than losing a Result.
/// A failed collector exposes its incomplete marker and cannot produce an admitted outcome.
pub(super) trait Collector {
    fn record_warning(&mut self, warning: CompileWarning);
}
#[cfg(test)]
impl Collector for Vec<CompileWarning> {
    fn record_warning(&mut self, warning: CompileWarning) {
        self.push(warning);
    }
}

#[derive(PartialEq)]
struct Failure {
    cause: PreparationStorageError,
    marker: CompileWarning,
}
#[derive(PartialEq)]
pub(super) struct Warnings {
    values: Vec<CompileWarning>,
    failure: Option<Failure>,
}
impl std::fmt::Debug for Warnings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.as_slice().fmt(f)
    }
}
impl Warnings {
    pub(super) fn new(ir: &GraphIr) -> Self {
        Self::from_quote(CompilerWarningStorageQuote::for_graph(ir))
    }
    fn from_quote(quote: Result<CompilerWarningStorageQuote, PreparationStorageError>) -> Self {
        let values =
            quote.and_then(|quote| STORAGE.reserve(quote.entries.get(), "compiler warnings"));
        match values {
            Ok(values) => Self {
                values,
                failure: None,
            },
            Err(cause) => Self {
                values: Vec::new(),
                failure: Some(Self::failure_value(cause)),
            },
        }
    }
    fn failure_value(cause: PreparationStorageError) -> Failure {
        Failure {
            cause,
            marker: CompileWarning::WarningStorageUnavailable { cause },
        }
    }
    fn fail(&mut self, cause: PreparationStorageError) {
        if self.failure.is_none() {
            self.values = Vec::new();
            self.failure = Some(Self::failure_value(cause));
        }
    }
    pub(super) fn failure(&self) -> Option<PreparationStorageError> {
        self.failure.as_ref().map(|failure| failure.cause)
    }
    pub(super) fn as_slice(&self) -> &[CompileWarning] {
        self.failure.as_ref().map_or(&self.values, |failure| {
            std::slice::from_ref(&failure.marker)
        })
    }
    pub(super) fn retain(&mut self, predicate: impl FnMut(&CompileWarning) -> bool) {
        // Cleanup cannot erase a failed collection or pretend its remaining rows are complete.
        if self.failure.is_none() {
            self.values.retain(predicate);
        }
    }
    pub(super) fn extend_from_slice(&mut self, warnings: &[CompileWarning]) {
        for warning in warnings {
            if self.failure.is_some() {
                break;
            }
            self.record_warning(*warning);
        }
    }
}
impl Collector for Warnings {
    fn record_warning(&mut self, warning: CompileWarning) {
        if let CompileWarning::WarningStorageUnavailable { cause } = warning {
            self.fail(cause);
            return;
        }
        if self.failure.is_some() {
            return;
        }
        if let Err(cause) = STORAGE.push(&mut self.values, warning, "compiler warnings") {
            self.fail(cause);
        }
    }
}

#[cfg(test)]
mod tests;
