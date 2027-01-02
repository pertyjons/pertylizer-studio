//! Deduplicated read-only derived tables carried on [`crate::plan::CompiledPlan`].
//!
//! Wavetable banks (band-limited mip-mapped), granular source tables, PADsynth waveforms,
//! and convolver IR spectra (both generated and sample-backed) are read-only once prepared.
//! Storing them once per distinct key in immutable plan storage (charged to
//! `PreparedImmutableBytes`) avoids duplicating them across polyphonic voices or identical
//! nodes in per-instance mutable history, and keys sample-backed tables by exact PCM
//! [`SampleDigest`] + shape so asset swaps never falsely match `same_tables`.

use std::sync::Arc;

use crate::convolution;
use crate::diagnostics::CompileError;
use crate::inserts::ConvolverSource;
use crate::ir::IrNodeKind;
use crate::node::kernels::PreparedNode;
use crate::plan::PreparedSlot;
use crate::quantities::{ChannelLayout, SampleRate};
use crate::sample::{PreparedSample, SampleDigest};
use crate::spectral::PAD_SIZE;
use crate::voice::{
    GrainSource, GrainSourceKind, PadSynthSettings, WavetableSelect, WavetableSource,
    grain_table_samples, wavetable,
};
use perty_core::effects::ImpulseResponse;

/// Structural key for a deduplicated read-only derived table.
///
/// Built-in tables compare exact parameters (with bit-exact float keys); sample-backed tables
/// key on the 64-bit `SampleDigest` plus frame count and channel layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TableKey {
    WavetableBank {
        bank: WavetableSelect,
    },
    WavetableSample {
        digest: SampleDigest,
        frame_count: u32,
        channels: ChannelLayout,
        frame_size: u16,
        waves: u16,
    },
    GranularOscWaveform {
        source: GrainSource,
        rate_bits: u32,
    },
    GranularOscSample {
        digest: SampleDigest,
        frame_count: u32,
        channels: ChannelLayout,
    },
    PadSynth {
        base_freq_bits: u32,
        bandwidth_bits: u32,
        detune_bits: u32,
        tilt_bits: u32,
        rate_bits: u32,
    },
    ConvolverGenerated {
        ir_type: ImpulseResponse,
        rate_bits: u32,
        layout: convolution::Layout,
    },
    ConvolverSample {
        digest: SampleDigest,
        frame_count: u32,
        channels: ChannelLayout,
        normalize: bool,
        rate_bits: u32,
        layout: convolution::Layout,
    },
}

impl TableKey {
    fn wavetable_bank(bank: WavetableSelect) -> (Self, usize) {
        (
            Self::WavetableBank { bank },
            wavetable::table_samples(wavetable::WAVES, wavetable::LENGTH),
        )
    }

    fn wavetable_sample(
        digest: SampleDigest,
        frame_count: u32,
        channels: ChannelLayout,
        frame_size: u16,
        waves: u16,
    ) -> (Self, usize) {
        (
            Self::WavetableSample {
                digest,
                frame_count,
                channels,
                frame_size,
                waves,
            },
            wavetable::table_samples(waves as usize, frame_size as usize),
        )
    }

    fn granular_waveform(source: GrainSource, rate: SampleRate) -> (Self, usize) {
        (
            Self::GranularOscWaveform {
                source,
                rate_bits: rate.as_f32().to_bits(),
            },
            grain_table_samples(rate.as_f32()),
        )
    }

    fn granular_sample(
        digest: SampleDigest,
        frame_count: u32,
        channels: ChannelLayout,
    ) -> (Self, usize) {
        (
            Self::GranularOscSample {
                digest,
                frame_count,
                channels,
            },
            frame_count as usize,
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

    fn convolver_generated(
        ir_type: ImpulseResponse,
        rate: SampleRate,
        layout: convolution::Layout,
    ) -> (Self, usize) {
        (
            Self::ConvolverGenerated {
                ir_type,
                rate_bits: rate.as_f32().to_bits(),
                layout,
            },
            layout.bank_samples(),
        )
    }

    fn convolver_sample(
        digest: SampleDigest,
        frame_count: u32,
        channels: ChannelLayout,
        normalize: bool,
        rate: SampleRate,
        layout: convolution::Layout,
    ) -> (Self, usize) {
        (
            Self::ConvolverSample {
                digest,
                frame_count,
                channels,
                normalize,
                rate_bits: rate.as_f32().to_bits(),
                layout,
            },
            layout.bank_samples(),
        )
    }
}

/// Exact table key and sample count (`f32` elements) for an IR node kind at `rate`.
pub(crate) fn key_of_kind(
    kind: IrNodeKind,
    rate: SampleRate,
    samples: &[PreparedSample],
) -> Option<(TableKey, usize)> {
    match kind {
        IrNodeKind::Wavetable { settings } => match settings.source {
            WavetableSource::Bank(bank) => Some(TableKey::wavetable_bank(bank)),
            WavetableSource::Sample {
                sample,
                frame_size,
                waves,
            } => {
                let pcm = samples.get(sample.index())?;
                Some(TableKey::wavetable_sample(
                    pcm.digest(),
                    pcm.frame_count.as_u32(),
                    pcm.channels,
                    frame_size,
                    waves,
                ))
            }
        },
        IrNodeKind::GranularOsc { settings } => match settings.source {
            GrainSourceKind::Waveform(source) => Some(TableKey::granular_waveform(source, rate)),
            GrainSourceKind::Sample { sample, .. } => {
                let pcm = samples.get(sample.index())?;
                Some(TableKey::granular_sample(
                    pcm.digest(),
                    pcm.frame_count.as_u32(),
                    pcm.channels,
                ))
            }
        },
        IrNodeKind::PadSynth { settings } => Some(TableKey::pad_synth(settings, rate)),
        IrNodeKind::Convolver { settings } => {
            let layout = convolution::Layout::new(settings, rate);
            match settings.source {
                ConvolverSource::Generated(ir_type) => {
                    Some(TableKey::convolver_generated(ir_type, rate, layout))
                }
                ConvolverSource::Sample {
                    sample, normalize, ..
                } => {
                    let pcm = samples.get(sample.index())?;
                    Some(TableKey::convolver_sample(
                        pcm.digest(),
                        pcm.frame_count.as_u32(),
                        pcm.channels,
                        normalize,
                        rate,
                        layout,
                    ))
                }
            }
        }
        _ => None,
    }
}

/// Exact table key and sample count (`f32` elements) for a prepared node record.
pub(crate) fn key_of_prepared(prepared: &PreparedNode) -> Option<(TableKey, usize)> {
    match prepared {
        PreparedNode::Wavetable {
            settings,
            sample_meta,
            ..
        } => match settings.source {
            WavetableSource::Bank(bank) => Some(TableKey::wavetable_bank(bank)),
            WavetableSource::Sample {
                frame_size, waves, ..
            } => {
                let (digest, frame_count, channels) = (*sample_meta)?;
                Some(TableKey::wavetable_sample(
                    digest,
                    frame_count,
                    channels,
                    frame_size,
                    waves,
                ))
            }
        },
        PreparedNode::GranularOsc {
            settings,
            rate,
            sample_meta,
            ..
        } => match settings.source {
            GrainSourceKind::Waveform(source) => Some(TableKey::granular_waveform(source, *rate)),
            GrainSourceKind::Sample { .. } => {
                let (digest, frame_count, channels) = (*sample_meta)?;
                Some(TableKey::granular_sample(digest, frame_count, channels))
            }
        },
        PreparedNode::PadSynth { settings, rate, .. } => {
            Some(TableKey::pad_synth(*settings, *rate))
        }
        PreparedNode::Convolver {
            settings,
            rate,
            layout,
            sample_meta,
        } => match settings.source {
            ConvolverSource::Generated(ir_type) => {
                Some(TableKey::convolver_generated(ir_type, *rate, *layout))
            }
            ConvolverSource::Sample { normalize, .. } => {
                let (digest, frame_count, channels) = (*sample_meta)?;
                Some(TableKey::convolver_sample(
                    digest,
                    frame_count,
                    channels,
                    normalize,
                    *rate,
                    *layout,
                ))
            }
        },
        _ => None,
    }
}

/// Fill `buffer` with the immutable derived table of `prepared`.
pub(crate) fn fill(
    prepared: &PreparedNode,
    samples: &[PreparedSample],
    buffer: &mut [f32],
) -> bool {
    match prepared {
        PreparedNode::Convolver {
            settings,
            rate,
            layout,
            ..
        } => convolution::initialize(*settings, *rate, *layout, samples, buffer),
        PreparedNode::Wavetable { settings, .. } => match settings.source {
            WavetableSource::Bank(bank) => wavetable::prepare_bank(bank, buffer),
            WavetableSource::Sample {
                sample,
                frame_size,
                waves,
            } => samples.get(sample.index()).is_some_and(|pcm| {
                wavetable::prepare_sample(pcm, waves as usize, frame_size as usize, buffer)
            }),
        },
        PreparedNode::GranularOsc { settings, rate, .. } => match settings.source {
            GrainSourceKind::Waveform(source) => {
                crate::voice::prepare_grain_table(source, *rate, buffer)
            }
            GrainSourceKind::Sample { sample, .. } => samples
                .get(sample.index())
                .is_some_and(|pcm| crate::voice::prepare_grain_sample(pcm, buffer)),
        },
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
    samples: &[PreparedSample],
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
            if !fill(node, samples, &mut pool[offset..offset + len]) {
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
