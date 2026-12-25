//! Nonshipping off-thread consumer of one captured authored sampler and its PCM leases.
//! This is a conformance bridge, not the complete saved-performance lowerer.
mod bank;
mod convert;
use bank::{BankPcmKey, StagedPcm};
pub use bank::{SamplerContent, SamplerResourceBank};
pub use convert::prepare_tuning;
use convert::{checked, derived_frame, derived_region};
#[cfg(test)]
use convert::{frame, region};
#[cfg(test)]
use perty_engine::quantities::SampleRate;
use perty_engine::{
    ir::{
        ExecutionScope, GraphIr, IrNodeKind, NodeId, NoteProducerDeclaration, PlanDeclarations,
        PortId, SignalDomain,
    },
    profile::HostProfile,
    quantities::{
        Amplitude, Cents, ChannelLayout, EventCount, HeldNoteCount, MidiNote, NormalizedValue,
        PreparedBytes, Seconds, Velocity,
    },
    sample::{
        KeyRange, LoopRegion, PitchTracking, PlayDirection, PlayMode, PlaybackRegion,
        PreparedSample, PreparedSampleStorageQuote, SampleFrame, SampleMap, SampleMapRef,
        SampleRef, SampleStorageError, SampleValueCount, SampleZone, VelocityRange,
        selection::{SelectionLimits, SelectionRequirements},
    },
    tuning::PreparedTuning,
};
use perty_project::{
    assets::{
        AssetEncoding, AssetId, CanonicalAssetLease, DerivedPcmFrame, DerivedPcmRegion,
        PcmPreparationAlgorithm, PcmPreparationError, PcmPreparationGeometry, PcmPreparationLimits,
        PcmPreparationProfile, PcmPreparationQuote, PcmShape, prepare_derived_pcm,
    },
    authoring::revision::ProjectSnapshot,
    graph::SamplerDefinition,
    sampling::ZoneSelection,
    tuning::TuningDefinition,
};
use thiserror::Error;
mod storage;
pub use storage::{SamplerBankEntries, SamplerBankStorageQuote, SamplerProgramStorageQuote};
#[cfg(test)]
#[path = "../../project/tests/support/sampler_bank_original.rs"]
pub(crate) mod original;
#[cfg(test)]
#[path = "../../project/tests/support/sampler_bank_rate_tests.rs"]
mod rate_tests;
#[cfg(test)]
#[path = "../../project/tests/support/sampler_bank_storage_tests.rs"]
mod storage_tests;

#[derive(Debug, Error)]
pub enum BridgeError {
    #[error("sampler bank backing layout overflows for {0}")]
    Layout(&'static str),
    #[error("sampler bank backing capacity violated for {0}")]
    Capacity(&'static str),
    #[error(transparent)]
    PcmStorage(#[from] SampleStorageError),
    #[error(transparent)]
    Preparation(#[from] PcmPreparationError),
    #[error("cannot reserve {what}: {source}")]
    Allocation {
        what: &'static str,
        #[source]
        source: std::collections::TryReserveError,
    },
    #[error("sampler bridge refuses unsupported or inconsistent {0}")]
    Unsupported(&'static str),
}
type Result<T> = std::result::Result<T, BridgeError>;

/// Exact integer renderer profile; fractional rates are refused, never rounded.
pub fn preparation_profile(host: HostProfile) -> Result<PcmPreparationProfile> {
    let rate = u32::try_from(
        perty_engine::time::FrameCount::per_second(host.capabilities().sample_rate()).as_u64(),
    )
    .map_err(|_| BridgeError::Unsupported("integer renderer rate"))?;
    if f64::from(rate) != f64::from(host.capabilities().sample_rate().as_f32()) {
        return Err(BridgeError::Unsupported("integer renderer rate"));
    }
    Ok(PcmPreparationProfile::linear_clamped_v1(
        perty_core::DeviceSampleRate::new(rate)
            .map_err(|_| BridgeError::Unsupported("integer renderer rate"))?,
    )?)
}

pub(super) fn source_geometry(
    shape: PcmShape,
    selected: perty_project::sampling::SampleRegion,
    profile: PcmPreparationProfile,
) -> Result<PcmPreparationGeometry> {
    // At an identical rate no interpolation reads across a crop boundary, so
    // one exact full-source image remains reusable by every authored crop.
    let selected = if shape.rate().as_device_rate() == profile.rate() {
        checked(
            perty_project::sampling::SampleRegion::new(
                perty_project::sampling::SampleFrame::new(0),
                perty_project::sampling::SampleFrame::new(shape.frames().as_u64()),
            ),
            "full source region",
        )?
    } else {
        selected
    };
    let geometry = PcmPreparationGeometry::for_source(shape, selected, profile)?;
    checked(
        u32::try_from(geometry.frames().as_usize()),
        "Core PCM frame count",
    )?;
    Ok(geometry)
}

/// Existing synthetic-voice conformance control. The owned patch adapter uses
/// the bank/content boundary directly and does not call this wrapper.
pub fn lower(
    snapshot: &ProjectSnapshot,
    node: &SamplerDefinition,
    tuning: &TuningDefinition,
    host: HostProfile,
    pcm_limit: PreparedBytes,
) -> Result<(GraphIr, HostProfile)> {
    let mut bank = SamplerResourceBank::new(snapshot, pcm_limit);
    let content = bank.prepare(node, tuning, host)?;
    let req = content.requirements;
    let host = host.with_sampler_selection(checked(
        SelectionLimits::new(
            req.zones(),
            req.work(),
            req.scratch(),
            checked(req.prepared_map_bytes(), "map layout")?,
        ),
        "selector limits",
    )?);
    let mut builder = GraphIr::builder();
    for sample in bank.samples {
        builder = builder.sample(sample);
    }
    let sampler = NodeId::new(1);
    let envelope = NodeId::new(2);
    let amp = NodeId::new(3);
    let output = NodeId::new(4);
    let ir = builder
        .sample_map(content.map)
        .node(sampler, content.kind, ExecutionScope::Voice)
        .node(
            envelope,
            IrNodeKind::Envelope {
                attack: Seconds::ZERO,
                decay: Seconds::ZERO,
                sustain: NormalizedValue::FULL,
                release: Seconds::ZERO,
                velocity_sensitivity: NormalizedValue::ZERO,
                shaping: perty_engine::voice::EnvelopeShaping::LINEAR,
            },
            ExecutionScope::Voice,
        )
        .node(amp, IrNodeKind::Amplifier, ExecutionScope::Voice)
        .node(output, IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (sampler, PortId::FIRST),
            (amp, PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (envelope, PortId::FIRST),
            (amp, perty_engine::node::AMPLIFIER_CONTROL),
            SignalDomain::Control,
        )
        .connect(
            (sampler, PortId::FIRST),
            (output, PortId::FIRST),
            SignalDomain::Audio,
        )
        .tuning(ExecutionScope::Voice, content.tuning)
        .declaring(PlanDeclarations {
            note_producers: vec![NoteProducerDeclaration {
                compiled: true,
                simultaneous_notes: HeldNoteCount::measured(1),
                simultaneous_holds: EventCount::NONE,
            }],
            held_notes: HeldNoteCount::measured(1),
            ..PlanDeclarations::default()
        })
        .build();
    Ok((checked(ir, "Core graph")?, host))
}
