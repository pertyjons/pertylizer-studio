//! Complete authored sampler material for real native PCM transaction tests.
use perty_core::{Cents, Gain, MidiNote};
use perty_project::{
    authoring::operations::*,
    automation::SongTick,
    choices::{PlayDirection, SamplerPlayMode},
    document::InstrumentCategory,
    notes::NoteVelocity,
    patterns::ClipLength,
    sampling::{
        KeyRange, SampleDefaults, SampleFrame, SampleRegion, SampleVelocity, SampleZoneSettings,
        UnitValue, VelocityRange, ZoneFineTune, ZoneGain, ZoneSelection,
    },
};
pub(super) fn draft(
    snapshot: &perty_project::authoring::revision::ProjectSnapshot,
) -> RecordedAudioDraft {
    RecordedAudioDraft {
        sample: RecordedSampleDraft {name: "Original take".into(), description: "Unmonitored stereo input".into(), defaults: SampleDefaults::new(Some(MidiNote::A4), Some(SampleRegion::new(SampleFrame::new(1), SampleFrame::new(7)).unwrap()), None).unwrap()},
        map: OneZoneMapDraft {name: "Exact explicit map".into(), selection: ZoneSelection::FirstMatch, settings: SampleZoneSettings::new(KeyRange::new(MidiNote::new(0).unwrap(), MidiNote::new(127).unwrap()).unwrap(), VelocityRange::new(SampleVelocity::new(UnitValue::MIN), SampleVelocity::new(UnitValue::MAX)).unwrap(), MidiNote::A4, ZoneFineTune::try_from(Cents::new(12.0).unwrap()).unwrap(), SampleRegion::new(SampleFrame::new(1), SampleFrame::new(7)).unwrap(), None, ZoneGain::try_from(Gain::new(0.7).unwrap()).unwrap()).unwrap()},
        sampler: RecordedSamplerDraft {
            name: "Take instrument".into(), description: "Owned fresh sampler".into(), category: InstrumentCategory::Fx, color: None,
            performance: serde_json::from_value(serde_json::json!({"midi_channel":{"omni":{}},"key_range":{"low":0,"high":127},"transpose":0.0,"max_voices":2,"allocation_mode":"polyphonic","stealing_strategy":"none","oversampling":"one","unison_detune":0.0,"unison_spread":0.0,"velocity_amp_sensitivity":1.0,"velocity_filter_sensitivity":0.0,"tuning":{"kind":"project_default"},"preview_octave":0,"glide_override":null,"sidechain":null})).unwrap(),
            trim: perty_project::values::LinearGain::try_from(Gain::new(0.9).unwrap()).unwrap(),
            patch: serde_json::from_value(serde_json::json!({"name":"Take patch","version":"1","description":"Preserved","notes":null,"author":null,"color":null,"tags":["recorded"]})).unwrap(),
            patch_trim: perty_project::values::LinearGain::try_from(Gain::new(0.8).unwrap()).unwrap(), node_description: "Source sampler".into(),
            parameters: SamplerParameters {pitch_tracking: false, level: perty_project::values::LinearGain::try_from(Gain::new(0.75).unwrap()).unwrap(), play_mode: SamplerPlayMode::Sustain, direction: PlayDirection::Reverse, velocity_sensitivity: UnitValue::try_from(0.6).unwrap(), fine_tune: perty_project::values::AuthoredCents::try_from(Cents::new(-3.0).unwrap()).unwrap(), start_offset: UnitValue::try_from(0.25).unwrap()},
            channel: serde_json::from_value(serde_json::json!({"volume":0.7,"pan":0.2,"mute":false})).unwrap(),
        },
        trigger: RecordedAudioTrigger {name: "Take trigger".into(), description: "Neutral root note".into(), start: SongTick::new(120), length: ClipLength::try_from(240).unwrap(), velocity: NoteVelocity::new(UnitValue::MAX)},
        track: snapshot.document().data().tracks[0].id(), mode: NoteCommitMode::Overdub,
    }
}
