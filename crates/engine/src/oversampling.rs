//! Instrument rate conversion at the voice-sum exit (ADR-0106).
use crate::quantities::SampleRate;
use crate::time::FrameCount;

/// Rate of the voice graph relative to the project clock.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[must_use]
pub enum InstrumentRate {
    #[default]
    Base,
    Double,
    Quadruple,
}

pub(crate) mod hot;
pub use hot::DecimatorPosition;

impl InstrumentRate {
    pub fn effective(self, base: SampleRate) -> Option<SampleRate> {
        let multiplier = match self {
            Self::Base => 1.0,
            Self::Double => 2.0,
            Self::Quadruple => 4.0,
        };
        let hz = base.as_f32() * multiplier;
        (hz <= SampleRate::MAX_SUPPORTED.as_f32())
            .then(|| SampleRate::new(hz).ok())
            .flatten()
    }

    /// Integer base-frame group delay with the last subframe of each pair retained.
    pub const fn latency(self) -> FrameCount {
        FrameCount::new(match self {
            Self::Base => 0,
            Self::Double => 23,
            Self::Quadruple => 26,
        })
    }

    /// Last possible nonzero output relative to the base frame of the final input.
    pub const fn tail(self) -> FrameCount {
        FrameCount::new(match self {
            Self::Base => 0,
            Self::Double => 47,
            Self::Quadruple => 53,
        })
    }
}

/// Validate rate requests before allocating an expanded graph.
pub(crate) fn validate(
    ir: &crate::ir::GraphIr,
    base: SampleRate,
) -> Result<(), crate::diagnostics::CompileError> {
    use crate::{diagnostics::CompileError, ir::SignalDomain};
    let mut requested = None;
    for declaration in ir.tunings() {
        let scope = declaration.scope();
        let rate = ir.scope_rate(scope);
        if rate == InstrumentRate::Base {
            continue;
        }
        if !scope.is_voice() || rate.effective(base).is_none() {
            return Err(CompileError::InstrumentRate { scope, rate, base });
        }
        requested = Some(scope);
    }
    if requested.is_none() {
        return Ok(());
    }
    for node in ir.nodes() {
        if ir.scope_rate(node.scope()) != InstrumentRate::Base
            && matches!(node.kind(), crate::ir::IrNodeKind::AudioInput { .. })
        {
            return Err(CompileError::InstrumentAudioInput { node: node.id() });
        }
    }
    for edge in ir.edges() {
        let from = edge.from().0;
        let to = edge.to().0;
        let (Some(source), Some(target)) = (ir.scope_of(from), ir.scope_of(to)) else {
            continue;
        };
        let source_rate = ir.scope_rate(source);
        let target_rate = ir.scope_rate(target);
        if source_rate != target_rate
            && (target.is_voice()
                || source_rate == InstrumentRate::Base
                || edge.domain() != SignalDomain::Audio
                || ir.is_modulation_source(to))
        {
            return Err(CompileError::InstrumentRateCrossing {
                edge: edge.id(),
                from,
                to,
            });
        }
    }
    for program in ir.scripts() {
        let target = program.node();
        for (source, _, _, _) in program.signals() {
            if ir.scope_of(source).map(|scope| ir.scope_rate(scope))
                != ir.scope_of(target).map(|scope| ir.scope_rate(scope))
            {
                return Err(CompileError::InstrumentScriptCrossing {
                    source_node: source,
                    target,
                });
            }
        }
    }
    for route in ir.modulations() {
        let source = route.source_kind().node();
        let target = route.target().0;
        if ir.scope_of(source).map(|scope| ir.scope_rate(scope))
            != ir.scope_of(target).map(|scope| ir.scope_rate(scope))
        {
            return Err(CompileError::InstrumentModulationCrossing {
                source_node: source,
                target,
            });
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
