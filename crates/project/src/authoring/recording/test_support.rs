//! Shared synthetic canonical recording fixtures; no native qualification.
use super::*;
use crate::{
    assets::{
        CanonicalAsset, CanonicalAssetLease, PcmShape, SourceChannelCount, SourceFrameCount,
        SourceSampleRate,
    },
    authoring::{
        compilation::{ActiveConfirmation, CompilationCoordinator, ConfirmationView},
        operations::*,
        revision::ProjectSnapshot,
    },
    automation::SongTick,
    document::InstrumentCategory,
    notes::NoteVelocity,
    patterns::ClipLength,
    sampling::{
        KeyRange, SampleDefaults, SampleFrame, SampleRegion, SampleVelocity, SampleZoneSettings,
        UnitValue, VelocityRange, ZoneFineTune, ZoneGain, ZoneSelection,
    },
};
use perty_core::{Cents, DeviceSampleRate, Gain, MidiNote};
fn samples() -> [f32; 16] {
    [
        0.1, -0.0, 0.2, -0.2, 0.3, -0.3, 0.0, -0.4, 0.5, -0.5, 0.6, -0.6, 0.7, -0.7, 0.8, -0.8,
    ]
}
pub(super) fn pcm() -> CanonicalAsset {
    CanonicalAsset::from_pcm(
        PcmShape::new(
            SourceSampleRate::try_from(DeviceSampleRate::new(48_000).unwrap()).unwrap(),
            SourceChannelCount::try_from(2).unwrap(),
            SourceFrameCount::try_from(8).unwrap(),
        ),
        &samples(),
    )
    .unwrap()
}
pub(super) fn draft(core: &ApplicationCore) -> RecordedAudioDraft {
    RecordedAudioDraft {
        sample: RecordedSampleDraft {name: "Original take".into(), description: "Unmonitored stereo input".into(), defaults: SampleDefaults::new(Some(MidiNote::A4), Some(SampleRegion::new(SampleFrame::new(1), SampleFrame::new(7)).unwrap()), None).unwrap()},
        map: OneZoneMapDraft {name: "Exact explicit map".into(), selection: ZoneSelection::FirstMatch, settings: SampleZoneSettings::new(KeyRange::new(MidiNote::MIN, MidiNote::MAX).unwrap(), VelocityRange::new(SampleVelocity::new(UnitValue::MIN), SampleVelocity::new(UnitValue::MAX)).unwrap(), MidiNote::A4, ZoneFineTune::try_from(Cents::new(12.0).unwrap()).unwrap(), SampleRegion::new(SampleFrame::new(1), SampleFrame::new(7)).unwrap(), None, ZoneGain::try_from(Gain::new(0.7).unwrap()).unwrap()).unwrap()},
        sampler: RecordedSamplerDraft {
            name: "Take instrument".into(), description: "Owned fresh sampler".into(), category: InstrumentCategory::Fx, color: None,
            performance: serde_json::from_value(serde_json::json!({"midi_channel":{"omni":{}},"key_range":{"low":0,"high":127},"transpose":0.0,"max_voices":2,"allocation_mode":"polyphonic","stealing_strategy":"none","oversampling":"one","unison_detune":0.0,"unison_spread":0.0,"velocity_amp_sensitivity":1.0,"velocity_filter_sensitivity":0.0,"tuning":{"kind":"project_default"},"preview_octave":0,"glide_override":null,"sidechain":null})).unwrap(),
            trim: perty_project::values::LinearGain::try_from(Gain::new(0.9).unwrap()).unwrap(),
            patch: serde_json::from_value(serde_json::json!({"name":"Take patch","version":"1","description":"Preserved","notes":null,"author":null,"color":null,"tags":["recorded"]})).unwrap(),
            patch_trim: perty_project::values::LinearGain::try_from(Gain::new(0.8).unwrap()).unwrap(), node_description: "Source sampler".into(),
            parameters: SamplerParameters {pitch_tracking: false, level: perty_project::values::LinearGain::try_from(Gain::new(0.75).unwrap()).unwrap(), play_mode: perty_project::choices::SamplerPlayMode::Sustain, direction: perty_project::choices::PlayDirection::Reverse, velocity_sensitivity: UnitValue::try_from(0.6).unwrap(), fine_tune: perty_project::values::AuthoredCents::try_from(Cents::new(-3.0).unwrap()).unwrap(), start_offset: UnitValue::try_from(0.25).unwrap()},
            channel: serde_json::from_value(serde_json::json!({"volume":0.7,"pan":0.2,"mute":false})).unwrap(),
        },
        trigger: RecordedAudioTrigger {name: "Take trigger".into(), description: "Neutral root note".into(), start: SongTick::new(120), length: ClipLength::try_from(240).unwrap(), velocity: NoteVelocity::new(UnitValue::MAX)},
        track: core.snapshot().document().data().tracks[0].id(), mode: NoteCommitMode::Overdub,
    }
}

pub(super) struct Evidence {
    pub(super) source: ProjectSnapshot,
    pub(super) confirmation: ConfirmationView,
    pub(super) pcm: CanonicalAssetLease,
    pub(super) mapping: RecordedPcmMapping,
    pub(super) selection: SourceInterval,
    pub(super) declared: Option<RecordingBytes>,
    pub(super) format: PcmShape,
}
impl RecordedPcmEvidence for Evidence {
    fn source_snapshot(&self) -> &ProjectSnapshot {
        &self.source
    }
    fn confirmation(&self) -> &ConfirmationView {
        &self.confirmation
    }
    fn pcm(&self) -> &CanonicalAssetLease {
        &self.pcm
    }
    fn source_selection(&self) -> SourceInterval {
        self.selection
    }
    fn mapping(&self) -> &RecordedPcmMapping {
        &self.mapping
    }
    fn format(&self) -> PcmShape {
        self.format
    }
    fn retained_bytes(&self) -> Result<RecordingBytes, RecordingError> {
        self.declared
            .map_or_else(|| evidence_bytes(&self.source, &self.pcm), Ok)
    }
}
// The common floor includes a complete independently priced read view.
pub(super) fn evidence_bytes(
    source: &ProjectSnapshot,
    pcm: &CanonicalAssetLease,
) -> Result<RecordingBytes, RecordingError> {
    OwnedAudioProjection::<Evidence>::minimum_retained_bytes(source, pcm)
}
pub(super) fn evidence(
    base: ProjectSnapshot,
    selection: SourceInterval,
    onset: u64,
    end: u64,
) -> Evidence {
    evidence_with_pcm(base, selection, onset, end, pcm().into_lease())
}
pub(super) fn evidence_with_pcm(
    base: ProjectSnapshot,
    selection: SourceInterval,
    onset: u64,
    end: u64,
    pcm: CanonicalAssetLease,
) -> Evidence {
    let mut coordinator = CompilationCoordinator::new(base.clone());
    let ticket = coordinator.begin_compilation().unwrap().unwrap();
    let _completion = coordinator.finish_compilation(ticket, Ok(())).unwrap();
    let ((), token) = coordinator.take_activation().unwrap().unwrap().into_parts();
    let active = ActiveConfirmation::unbooked(coordinator.confirm_bound_activation(token).unwrap());
    let confirmation = active.view().clone();
    Evidence {
        source: base,
        confirmation,
        format: pcm.asset().pcm_shape().unwrap(),
        pcm,
        mapping: RecordedPcmMapping::new(
            RecordedNominalFrame::new(100),
            RecordedNominalFrame::new(108),
            SongTick::new(onset),
            SongTick::new(end),
            NativeFrameError::new(-2),
            NativeFrameError::new(3),
        )
        .unwrap(),
        selection,
        declared: None,
    }
}
pub(super) fn selection() -> SourceInterval {
    SourceInterval::new(SongTick::new(10), SongTick::new(30)).unwrap()
}
pub(super) fn limits() -> RecordingLimits {
    RecordingLimits {
        rows: CaptureRowCount::new(2),
        total_bytes: RecordingBytes::new(16_000_000),
        projection_notes: RecordedNoteCount::new(64),
        projection_bytes: RecordingBytes::new(1_000_000),
        receipt_bytes: RecordingBytes::new(32_768),
        pinned_bytes: RecordingBytes::new(1_000_000),
        preparation_bytes: RecordingBytes::new(4_000_000),
    }
}
pub(super) fn context(
    core: &ApplicationCore,
    quantization: RecordingQuantization,
) -> AudioArmContext<Evidence> {
    AudioArmContext::new(core.snapshot(), selection(), quantization, draft(core)).unwrap()
}
pub(super) fn first(context: &AudioArmContext<Evidence>) -> ImportRecordedAudio {
    context.first_draft(RecordingBytes::new(1_000_000)).unwrap()
}
