//! Deduplicated read-only derived tables carried on [`crate::plan::CompiledPlan`].
//!
//! Wavetable banks, granular source tables, PADsynth waveforms and convolver IR spectra
//! are read-only once prepared. Storing them once per distinct key in immutable plan
//! storage (charged to `PreparedImmutableBytes`) avoids duplicating them across polyphonic
//! voices or identical nodes in per-instance mutable history.

use std::sync::Arc;

use crate::convolution;
use crate::diagnostics::CompileError;
use crate::ir::IrNodeKind;
use crate::node::kernels::PreparedNode;
use crate::plan::PreparedSlot;
use crate::quantities::SampleRate;
use crate::spectral::PAD_SIZE;
use crate::voice::{
    GrainSource, PadSynthSettings, WavetableSelect, grain_table_samples, wavetable,
};
use perty_core::effects::ImpulseResponse;

/// Exact structural key for a deduplicated read-only derived table.
///
/// Compared structurally (with bit-exact float keys) rather than by hash alone so two
/// distinct tables can never collide and share storage.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TableKey {
    Wavetable {
        bank: WavetableSelect,
    },
    GranularOsc {
        source: GrainSource,
        rate_bits: u32,
    },
    PadSynth {
        base_freq_bits: u32,
        bandwidth_bits: u32,
        detune_bits: u32,
        tilt_bits: u32,
        rate_bits: u32,
    },
    Convolver {
        ir_type: ImpulseResponse,
        rate_bits: u32,
        layout: convolution::Layout,
    },
}

impl TableKey {
    fn wavetable(bank: WavetableSelect) -> (Self, usize) {
        (Self::Wavetable { bank }, wavetable::SAMPLES)
    }

    fn granular(source: GrainSource, rate: SampleRate) -> (Self, usize) {
        (
            Self::GranularOsc {
                source,
                rate_bits: rate.as_f32().to_bits(),
            },
            grain_table_samples(rate.as_f32()),
        )
    }

    fn pad_synth(settings: PadSynthSettings, rate: SampleRate) -> (Self, usize) {
        (
            Self::PadSynth {
                base_freq_bits: settings.base_freq.as_f32().to_bits(),
                bandwidth_bits: settings.bandwidth.as_f32().to_bits(),
                detune_bits: settings.detune.as_f32().to_bits(),
                tilt_bits: settings.tilt.as_f32().to_bits(),
                rate_bits: rate.as_f32().to_bits(),
            },
            PAD_SIZE,
        )
    }

    fn convolver(
        ir_type: ImpulseResponse,
        rate: SampleRate,
        layout: convolution::Layout,
    ) -> (Self, usize) {
        (
            Self::Convolver {
                ir_type,
                rate_bits: rate.as_f32().to_bits(),
                layout,
            },
            layout.bank_samples(),
        )
    }
}

/// Exact table key and sample count (`f32` elements) for an IR node kind at `rate`.
pub(crate) fn key_of_kind(kind: IrNodeKind, rate: SampleRate) -> Option<(TableKey, usize)> {
    match kind {
        IrNodeKind::Wavetable { settings } => Some(TableKey::wavetable(settings.bank)),
        IrNodeKind::GranularOsc { settings } => Some(TableKey::granular(settings.source, rate)),
        IrNodeKind::PadSynth { settings } => Some(TableKey::pad_synth(settings, rate)),
        IrNodeKind::Convolver { settings } => {
            let layout = convolution::Layout::new(settings, rate);
            Some(TableKey::convolver(settings.ir_type, rate, layout))
        }
        _ => None,
    }
}

/// Exact table key and sample count (`f32` elements) for a prepared node record.
pub(crate) fn key_of_prepared(prepared: &PreparedNode) -> Option<(TableKey, usize)> {
    match prepared {
        PreparedNode::Wavetable { settings, .. } => Some(TableKey::wavetable(settings.bank)),
        PreparedNode::GranularOsc { settings, rate, .. } => {
            Some(TableKey::granular(settings.source, *rate))
        }
        PreparedNode::PadSynth { settings, rate, .. } => {
            Some(TableKey::pad_synth(*settings, *rate))
        }
        PreparedNode::Convolver {
            settings,
            rate,
            layout,
        } => Some(TableKey::convolver(settings.ir_type, *rate, *layout)),
        _ => None,
    }
}

/// Fill `buffer` with the immutable derived table of `prepared`.
pub(crate) fn fill(prepared: &PreparedNode, buffer: &mut [f32]) -> bool {
    match prepared {
        PreparedNode::Convolver {
            settings,
            rate,
            layout,
        } => convolution::initialize(*settings, *rate, *layout, buffer),
        PreparedNode::Wavetable { settings, .. } => wavetable::prepare(settings.bank, buffer),
        PreparedNode::GranularOsc { settings, rate, .. } => {
            crate::voice::prepare_grain_table(*settings, *rate, buffer)
        }
        PreparedNode::PadSynth { settings, rate, .. } => {
            crate::spectral::prepare_pad(*settings, *rate, buffer)
        }
        _ => buffer.is_empty(),
    }
}

/// Deduplicated immutable derived tables and per-`PreparedNode` `(offset, len)` ranges.
pub(crate) struct PreparedTables {
    pub(crate) data: Arc<[f32]>,
    pub(crate) ranges: Box<[(usize, usize)]>,
}

/// Build the deduplicated immutable table pool and per-`PreparedNode` `(offset, len)` ranges.
pub(crate) fn prepare_tables(
    prepared_nodes: &[PreparedNode],
) -> Result<PreparedTables, CompileError> {
    let mut keys: Vec<(TableKey, (usize, usize))> = Vec::new();
    let mut pool: Vec<f32> = Vec::new();
    let mut ranges: Vec<(usize, usize)> = Vec::new();
    for (index, node) in prepared_nodes.iter().enumerate() {
        let Some((key, len)) = key_of_prepared(node) else {
            continue;
        };
        if ranges.is_empty() {
            ranges.resize(prepared_nodes.len(), (0, 0));
        }
        let range = if let Some((_, existing)) = keys.iter().find(|(k, _)| *k == key) {
            *existing
        } else {
            let offset = pool.len();
            pool.resize(offset + len, 0.0);
            if !fill(node, &mut pool[offset..offset + len]) {
                return Err(CompileError::InvalidHistoryStorage {
                    record: PreparedSlot::new(index),
                });
            }
            let range = (offset, len);
            keys.push((key, range));
            range
        };
        ranges[index] = range;
    }
    Ok(PreparedTables {
        data: Arc::from(pool),
        ranges: ranges.into_boxed_slice(),
    })
}

/// Whether `old` and `new` produce the exact same derived immutable table.
pub(crate) fn same_tables(old: &PreparedNode, new: &PreparedNode) -> bool {
    key_of_prepared(old) == key_of_prepared(new)
}
