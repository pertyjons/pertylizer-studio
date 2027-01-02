//! The authored document through the public API, as another crate uses it.
mod asset_boundaries;
mod automation_only;
#[path = "../support/note_rack_fixture.rs"]
mod canonical_fixture;
mod editor_surface;
mod instrument_ownership;
#[path = "../support/native_configurations.rs"]
mod native_configurations;
mod parameter_reference_audit;
mod reusable_sources;
mod sample_map_editor;
mod strict_json;
mod tagged_tuning;
mod tests {
    use super::{canonical_fixture, native_configurations};
    use perty_core::{
        midi::MidiNote,
        oscillator::{AntiAliasMode, FmMode, Waveform},
        sampler::{PlayDirection, SamplerPlayMode},
        units::{Cents, DeviceSampleRate, Gain},
    };
    use perty_project::{
        assets::{
            CanonicalAsset, CanonicalAssets, PcmShape, SourceChannelCount, SourceFrameCount,
            SourceSampleRate,
        },
        authoring::{AllocationAuthority, AllocationBatch},
        document::{ProjectCandidate, ProjectDocument},
        graph::{GraphNode, NodeDefinition},
        identity::{GraphId, NodeId, PersistentId, ScriptStateId},
        note_grid::{NoteGrid, NoteGridConfig, NoteGridNode, NoteGridOutput},
        sampling::{
            KeyRange, SampleAsset, SampleDefaults, SampleFrame, SampleMap, SampleOrigin,
            SampleRegion, SampleSource, SampleZone, SampleZoneSettings, SamplingData,
            VelocityRange, ZoneFineTune, ZoneGain, ZoneSelection,
        },
        script_bindings::ScriptBindingTable,
        script_parameters::ScriptParameterState,
        scripts::{ScriptDefinition, ScriptDomain},
    };
    use serde_json::{Value, json};
    const INVALID_SOURCE: &str = "deliberately uncompileable: )\0";
    fn mint<I: PersistentId>(batch: &mut AllocationBatch) -> I {
        batch.allocate().unwrap()
    }
    fn bank() -> CanonicalAssets {
        let mut bank = CanonicalAssets::default();
        let id = bank
            .insert(
                CanonicalAsset::from_pcm(
                    PcmShape::new(
                        SourceSampleRate::try_from(DeviceSampleRate::CD_QUALITY).unwrap(),
                        SourceChannelCount::try_from(1).unwrap(),
                        SourceFrameCount::try_from(8).unwrap(),
                    ),
                    &[0.125, -0.25, 0.5, -0.75, 0.0, 0.25, -0.5, 1.0],
                )
                .unwrap(),
            )
            .unwrap();
        assert_eq!(
            bank.get(id, perty_project::assets::AssetEncoding::PcmF32LeV1)
                .unwrap()
                .id(),
            id
        );
        bank
    }
    fn script(batch: &mut AllocationBatch, domain: ScriptDomain) -> ScriptDefinition {
        ScriptDefinition::new(
            domain,
            INVALID_SOURCE.to_owned().into(),
            mint::<ScriptStateId>(batch),
            ScriptParameterState::empty(),
            ScriptBindingTable::empty(),
        )
    }
    // Exhaustive over the current vocabulary: a new variant must acquire a
    // constructive witness, rather than inheriting this serialization claim.
    fn kind(node: &NodeDefinition) -> &'static str {
        match node {
            NodeDefinition::Script(_) => "script",
            NodeDefinition::Oscillator(_) => "oscillator",
            NodeDefinition::Amplifier(_) => "amplifier",
            NodeDefinition::Sampler(_) => "sampler",
            NodeDefinition::ModMatrix(_) => "mod_matrix",
            NodeDefinition::LevelMeter(_) => "level_meter",
            NodeDefinition::Oscilloscope(_) => "oscilloscope",
            NodeDefinition::SignalMonitor(_) => "signal_monitor",
            NodeDefinition::SpectrumAnalyzer(_) => "spectrum_analyzer",
            NodeDefinition::AudioInput(_) => "audio_input",
            NodeDefinition::AudioUtility(_) => "audio_utility",
            NodeDefinition::Chorus(_) => "chorus",
            NodeDefinition::Compressor(_) => "compressor",
            NodeDefinition::NoiseGate(_) => "noise_gate",
            NodeDefinition::SlewLimiter(_) => "slew_limiter",
            NodeDefinition::SampleHold(_) => "sample_hold",
            NodeDefinition::ClockDivider(_) => "clock_divider",
            NodeDefinition::Attenuverter(_) => "attenuverter",
            NodeDefinition::CombFilter(_) => "comb_filter",
            NodeDefinition::FmSynth(_) => "fm_synth",
            NodeDefinition::Delay(_) => "delay",
            NodeDefinition::Waveshaper(_) => "waveshaper",
            NodeDefinition::Phaser(_) => "phaser",
            NodeDefinition::Univibe(_) => "univibe",
            NodeDefinition::Flanger(_) => "flanger",
            NodeDefinition::EnsembleChorus(_) => "ensemble_chorus",
            NodeDefinition::TransientShaper(_) => "transient_shaper",
            NodeDefinition::CrossoverSplitter(_) => "crossover_splitter",
            NodeDefinition::FrequencyShifter(_) => "frequency_shifter",
            NodeDefinition::ModalResonator(_) => "modal_resonator",
            NodeDefinition::BbdDelay(_) => "bbd_delay",
            NodeDefinition::ReverseGateReverb(_) => "reverse_gate_reverb",
            NodeDefinition::GranularFx(_) => "granular_fx",
            NodeDefinition::ShimmerReverb(_) => "shimmer_reverb",
            NodeDefinition::Vocoder(_) => "vocoder",
            NodeDefinition::SubOscillator(_) => "sub_oscillator",
            NodeDefinition::AdditiveOsc(_) => "additive_osc",
            NodeDefinition::AmFormant(_) => "am_formant",
            NodeDefinition::MechanicalNoise(_) => "mechanical_noise",
            NodeDefinition::RingMod(_) => "ring_mod",
            NodeDefinition::LadderFilter(_) => "ladder_filter",
            NodeDefinition::FormantFilter(_) => "formant_filter",
            NodeDefinition::BodyResonance(_) => "body_resonance",
            NodeDefinition::EnvelopeFollower(_) => "envelope_follower",
            NodeDefinition::DriftGenerator(_) => "drift_generator",
            NodeDefinition::BeatDetector(_) => "beat_detector",
            NodeDefinition::ChaoticOsc(_) => "chaotic_osc",
            NodeDefinition::Convolver(_) => "convolver",
            NodeDefinition::Euclidean(_) => "euclidean",
            NodeDefinition::Fof(_) => "fof",
            NodeDefinition::Fooglers(_) => "fooglers",
            NodeDefinition::FractalOsc(_) => "fractal_osc",
            NodeDefinition::GranularOsc(_) => "granular_osc",
            NodeDefinition::KeyboardPanner(_) => "keyboard_panner",
            NodeDefinition::KineticModulator(_) => "kinetic_modulator",
            NodeDefinition::LaSynth(_) => "la_synth",
            NodeDefinition::MathOscillator(_) => "math_oscillator",
            NodeDefinition::PadSynth(_) => "pad_synth",
            NodeDefinition::PhaseVocoder(_) => "phase_vocoder",
            NodeDefinition::PitchTracker(_) => "pitch_tracker",
            NodeDefinition::RandomGates(_) => "random_gates",
            NodeDefinition::SidOscillator(_) => "sid_oscillator",
            NodeDefinition::SpatialPanner(_) => "spatial_panner",
            NodeDefinition::SpectralBlur(_) => "spectral_blur",
            NodeDefinition::TuringMachine(_) => "turing_machine",
            NodeDefinition::VectorMixer(_) => "vector_mixer",
            NodeDefinition::VocalTract(_) => "vocal_tract",
            NodeDefinition::VoiceSynth(_) => "voice_synth",
            NodeDefinition::MidSide(_) => "mid_side",
            NodeDefinition::TiltEq(_) => "tilt_eq",
            NodeDefinition::Distortion(_) => "distortion",
            NodeDefinition::Envelope(_) => "envelope",
            NodeDefinition::Eq(_) => "eq",
            NodeDefinition::Filter(_) => "filter",
            NodeDefinition::Lfo(_) => "lfo",
            NodeDefinition::Limiter(_) => "limiter",
            NodeDefinition::Mixer(_) => "mixer",
            NodeDefinition::Mseg(_) => "mseg",
            NodeDefinition::Noise(_) => "noise",
            NodeDefinition::Reverb(_) => "reverb",
            NodeDefinition::StereoOutput(_) => "stereo_output",
            NodeDefinition::WavetableOscillator(_) => "wavetable_oscillator",
        }
    }
    pub(super) fn fixture() -> (ProjectDocument, CanonicalAssets) {
        let (mut candidate, _unused_bank) = canonical_fixture::fixture();
        let assets = bank();
        let pcm = CanonicalAsset::from_pcm(
            PcmShape::new(
                SourceSampleRate::try_from(DeviceSampleRate::CD_QUALITY).unwrap(),
                SourceChannelCount::try_from(1).unwrap(),
                SourceFrameCount::try_from(8).unwrap(),
            ),
            &[0.125, -0.25, 0.5, -0.75, 0.0, 0.25, -0.5, 1.0],
        )
        .unwrap()
        .id();
        let authority = AllocationAuthority::open(candidate.allocation.clone());
        let mut batch = authority.begin();
        let sample = SampleAsset::new(
            mint(&mut batch),
            "Source PCM".into(),
            "Authored provenance".into(),
            pcm,
            SampleDefaults::new(None, None, None).unwrap(),
            SampleSource::new(SampleOrigin::Generated {}, None),
        );
        let map = SampleMap::new(
            mint(&mut batch),
            "One zone".into(),
            ZoneSelection::FirstMatch,
            vec![SampleZone::new(
                mint(&mut batch),
                sample.id(),
                SampleZoneSettings::new(
                    KeyRange::FULL,
                    VelocityRange::FULL,
                    MidiNote::A4,
                    ZoneFineTune::try_from(Cents::ZERO).unwrap(),
                    SampleRegion::new(SampleFrame::new(0), SampleFrame::new(8)).unwrap(),
                    None,
                    ZoneGain::try_from(Gain::UNITY).unwrap(),
                )
                .unwrap(),
            )],
        )
        .unwrap();
        let map_id = map.id();
        candidate.sampling = SamplingData::new(vec![sample], vec![map]).unwrap();
        let mut definitions: Vec<NodeDefinition> = native_configurations::cases()
            .into_iter()
            .map(|(kind, body)| serde_json::from_str(&json!({kind:body}).to_string()).unwrap())
            .collect();
        for value in [
            json!({"oscillator":{"waveform":Waveform::default(),"frequency":440.0,"detune":0.0,"octave":0.0,"pulse_width":0.5,"level":1.0,"phase":0.0,"fm_mode":FmMode::default(),"fm_amount":0.0,"unison_voices":1,"unison_detune":0.0,"unison_spread":0.0,"unison_phase_random":0.0,"cross_mod_amount":0.0,"anti_alias":AntiAliasMode::default(),"glide_time":0.0}}),
            json!({"amplifier":{"level":1.0,"pan":0.0,"cv_bipolar":false}}),
            json!({"sampler":{"map":map_id,"pitch_tracking":true,"level":1.0,"play_mode":SamplerPlayMode::default(),"direction":PlayDirection::default(),"velocity_sensitivity":1.0,"fine_tune":0.0,"start_offset":0.0}}),
        ] {
            definitions.push(serde_json::from_str(&value.to_string()).unwrap());
        }
        definitions.push(NodeDefinition::Script(script(
            &mut batch,
            ScriptDomain::AudioMono,
        )));
        let slots: Vec<_> = (0..16)
            .map(|position| {
                json!({
                    "position": position,
                    "source": {"macro": "velocity"},
                    "destination": null,
                    "amount": 0.0,
                    "enabled": false,
                    "script": {
                        "id": mint::<NodeId>(&mut batch),
                        "description": "Uncompiled control intent",
                        "definition": script(&mut batch, ScriptDomain::Control)
                    }
                })
            })
            .collect();
        definitions.push(
            serde_json::from_str(&json!({"mod_matrix":{"slots":slots,"next_slot":16}}).to_string())
                .unwrap(),
        );
        assert_eq!(definitions.len(), 80);
        let names: std::collections::BTreeSet<_> = definitions.iter().map(kind).collect();
        assert_eq!(names.len(), 80);
        for definition in definitions {
            let node = mint(&mut batch);
            candidate
                .master
                .effects
                .effects
                .push(perty_project::graph::Effect {
                    node: GraphNode {
                        id: node,
                        description: "Plain authored configuration".into(),
                        definition,
                    },
                    bypassed: false,
                });
        }
        let graph: GraphId = mint(&mut batch);
        let node: NodeId = mint(&mut batch);
        candidate.note_graphs.push(NoteGrid {
            id: graph,
            name: "Uncompiled Note Script".into(),
            description: String::new(),
            color: None,
            nodes: vec![NoteGridNode {
                id: node,
                description: String::new(),
                config: NoteGridConfig::Script {
                    source: INVALID_SOURCE.into(),
                },
            }],
            edges: vec![],
            output: NoteGridOutput::Node(node),
        });
        candidate.patterns[0].note_graph = Some(graph);
        candidate.metadata.description =
            "User text may contain engine_snapshot, runtime_snapshot, prepared and GUI as authored prose"
                .into();
        candidate.allocation = batch.candidate_snapshot(&authority).unwrap();
        (candidate.validate(&assets).unwrap(), assets)
    }
    #[test]
    fn captured_authoring_serializes_after_its_asset_bank_is_destroyed() {
        let (document, assets) = fixture();
        assert_eq!(document.data().master.effects.effects.len(), 80);
        let before = serde_json::to_vec(&document).unwrap();
        drop(assets);
        let after = serde_json::to_vec(&document).unwrap();
        assert_eq!(before, after);
        assert_eq!(serde_json::to_vec(&document).unwrap(), after);
        let decoded: ProjectCandidate = serde_json::from_slice(&after).unwrap();
        assert!(
            decoded
                .clone()
                .validate(&CanonicalAssets::default())
                .is_err(),
            "referenced PCM is real, not an empty-root witness"
        );
        let restored = decoded.validate(&bank()).unwrap();
        assert_eq!(restored, document);
        assert_eq!(serde_json::to_vec(&restored).unwrap(), after);
        let value: Value = serde_json::from_slice(&after).unwrap();
        assert_eq!(value["sampling"]["samples"].as_array().unwrap().len(), 1);
        assert_eq!(
            value["tunings"][0]["mapping"]["degrees"]
                .as_array()
                .unwrap()
                .len(),
            128
        );
        assert_eq!(
            value["note_graphs"][0]["nodes"][0]["config"]["script"]["source"],
            json!(INVALID_SOURCE)
        );
        let scripts: Vec<_> = value["master"]["effects"]["effects"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|e| e["node"]["definition"].get("script"))
            .collect();
        let matrix = value["master"]["effects"]["effects"]
            .as_array()
            .unwrap()
            .iter()
            .find_map(|e| e["node"]["definition"].get("mod_matrix"))
            .unwrap();
        assert_eq!(matrix["slots"][0]["source"], json!({"macro":"velocity"}));
        assert_eq!(scripts.len(), 1);
        assert_eq!(scripts[0]["source"], json!(INVALID_SOURCE));
    }
    #[test]
    fn authored_words_are_data_and_unknown_runtime_fields_are_refused() {
        let (document, assets) = fixture();
        let mut value = serde_json::to_value(&document).unwrap();
        assert!(
            value["metadata"]["description"]
                .as_str()
                .unwrap()
                .contains("engine_snapshot")
        );
        value["runtime_snapshot"] = json!({"audio_clock":42});
        assert!(
            serde_json::from_value::<ProjectCandidate>(value)
                .unwrap_err()
                .to_string()
                .contains("unknown field")
        );
        drop(assets);
    }
}
