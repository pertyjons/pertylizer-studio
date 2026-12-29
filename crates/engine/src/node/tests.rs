use super::*;
use crate::quantities::{Amplitude, Gain};
use crate::time::PlanPosition;

mod derived_facts;
mod every_kind;
pub(super) use every_kind::*;
mod robustness;
mod settings;

/// An IR holding one prepared sample and a one-zone map naming it, so the sampler
/// kind can be prepared like every other (ADR-0026).
fn sampler_fixture() -> crate::ir::GraphIr {
    use crate::sample::{
        PlaybackRegion, PreparedSample, SampleFrame, SampleMap, SampleRef, SampleZone,
    };
    let sample = PreparedSample::prepare(
        vec![0.0, 0.5, -0.5, 0.25],
        ChannelLayout::Mono,
        SampleRate::new(48_000.0).expect("a real rate"),
    )
    .expect("four finite frames prepare");
    let region = PlaybackRegion::new(SampleFrame::FIRST, SampleFrame::new(4))
        .expect("a region of four frames");
    let zone = SampleZone::new(
        SampleRef::new(0),
        crate::quantities::MidiNote::new(60).expect("a keyboard position"),
        region,
    );
    crate::ir::GraphIr::builder()
        .sample(sample)
        .sample_map(SampleMap::new(vec![zone]))
        .build()
        .expect("a plan with one sample and one map builds")
}

/// Every kind this phase has, so a scan over them is a scan over all of them.
/// `SOUND-INV-033` and `SOUND-INV-035`: the latency kind alone imposes a latency, exactly
/// its authored frames, and each kind's tail is stated or honestly unstated — `Some(0)`
/// for a per-frame kind or a source, `None` for the kinds that keep signal without a rule.
#[test]
fn only_the_latency_kind_declares_a_latency_and_it_is_its_authored_frames() {
    let rate = SampleRate::new(48_000.0).expect("a rate");
    for kind in every_kind() {
        let timing = timing_of(kind, rate);
        let expected_latency = match kind {
            IrNodeKind::Latency { frames } => frames,
            IrNodeKind::Limiter { settings } => {
                FrameCount::new(limiter_line(settings, rate) as u64)
            }
            IrNodeKind::Convolver { .. } => {
                FrameCount::new(crate::convolution::LATENCY_FRAMES as u64)
            }
            IrNodeKind::PhaseVocoder { settings } => {
                FrameCount::new((settings.fft_size.size() - 1) as u64)
            }
            IrNodeKind::SpectralBlur { settings } => {
                FrameCount::new((settings.fft_size.size() - 1) as u64)
            }
            IrNodeKind::FeedbackDelay => FrameCount::QUANTUM,
            _ => FrameCount::ZERO,
        };
        assert_eq!(timing.latency, expected_latency, "{kind:?}");
        let expected_tail = match kind {
            IrNodeKind::FeedbackDelay
            | IrNodeKind::Filter { .. }
            | IrNodeKind::Envelope { .. }
            | IrNodeKind::AuxEnvelope { .. }
            | IrNodeKind::Sampler { .. }
            | IrNodeKind::NoteSampler { .. }
            | IrNodeKind::Script { .. }
            | IrNodeKind::AudioScript { .. }
            | IrNodeKind::TransientShaper { .. }
            | IrNodeKind::CrossoverSplitter { .. }
            | IrNodeKind::FrequencyShifter { .. }
            | IrNodeKind::ModalResonator { .. }
            | IrNodeKind::BbdDelay { .. }
            | IrNodeKind::Reverb { .. }
            | IrNodeKind::Chorus { .. }
            | IrNodeKind::Eq { .. }
            | IrNodeKind::Limiter { .. }
            | IrNodeKind::ReverseGateReverb { .. }
            | IrNodeKind::GranularFx { .. }
            | IrNodeKind::ShimmerReverb { .. }
            | IrNodeKind::Convolver { .. }
            | IrNodeKind::PhaseVocoder { .. }
            | IrNodeKind::SpectralBlur { .. }
            | IrNodeKind::Vocoder { .. }
            | IrNodeKind::BodyResonance { .. }
            | IrNodeKind::VectorMixer { .. }
            | IrNodeKind::LadderFilter { .. }
            | IrNodeKind::FormantFilter { .. }
            | IrNodeKind::DriftGenerator { .. }
            | IrNodeKind::SubOscillator { .. }
            | IrNodeKind::AdditiveOsc { .. }
            | IrNodeKind::AmFormant { .. }
            | IrNodeKind::RingMod { .. }
            | IrNodeKind::Noise { .. }
            | IrNodeKind::Wavetable { .. }
            | IrNodeKind::Mseg { .. }
            | IrNodeKind::MechanicalNoise { .. }
            | IrNodeKind::KineticModulator { .. }
            | IrNodeKind::Fooglers { .. }
            | IrNodeKind::PadSynth { .. }
            | IrNodeKind::ChaoticOsc { .. }
            | IrNodeKind::MathOscillator { .. }
            | IrNodeKind::BeatDetector { .. }
            | IrNodeKind::PitchTracker { .. }
            | IrNodeKind::KeyboardPanner { .. }
            | IrNodeKind::FractalOsc { .. }
            | IrNodeKind::Euclidean { .. }
            | IrNodeKind::RandomGates { .. }
            | IrNodeKind::TuringMachine { .. }
            | IrNodeKind::GranularOsc { .. }
            | IrNodeKind::VocalTract { .. }
            | IrNodeKind::SpatialPanner { .. }
            | IrNodeKind::Fof { .. }
            | IrNodeKind::VoiceSynth { .. }
            | IrNodeKind::SidOscillator { .. }
            | IrNodeKind::Oscillator { .. }
            | IrNodeKind::MultimodeFilter { .. }
            | IrNodeKind::LaSynth { .. }
            | IrNodeKind::EnvelopeFollower { .. }
            | IrNodeKind::Phaser { .. }
            | IrNodeKind::Univibe { .. }
            | IrNodeKind::Flanger { .. }
            | IrNodeKind::EnsembleChorus { .. }
            | IrNodeKind::NoteScript { .. } => None,
            IrNodeKind::TiltEq { .. }
            | IrNodeKind::Distortion { .. }
            | IrNodeKind::HardClipDistortion { .. }
            | IrNodeKind::TubeDistortion { .. }
            | IrNodeKind::FoldbackDistortion { .. }
            | IrNodeKind::BitcrushDistortion { .. }
            | IrNodeKind::VariableDistortion { .. }
            | IrNodeKind::Delay { .. } => Some(timing.tail.expect("stated")),
            IrNodeKind::Latency { frames } => Some(frames),
            _ => Some(FrameCount::ZERO),
        };
        assert_eq!(timing.tail, expected_tail, "{kind:?}");
        let keeps_history = matches!(
            kind,
            IrNodeKind::Flanger { .. }
                | IrNodeKind::ModalResonator { .. }
                | IrNodeKind::BbdDelay { .. }
                | IrNodeKind::Reverb { .. }
                | IrNodeKind::Chorus { .. }
                | IrNodeKind::Limiter { .. }
                | IrNodeKind::ReverseGateReverb { .. }
                | IrNodeKind::GranularFx { .. }
                | IrNodeKind::ShimmerReverb { .. }
                | IrNodeKind::Convolver { .. }
                | IrNodeKind::PhaseVocoder { .. }
                | IrNodeKind::SpectralBlur { .. }
                | IrNodeKind::Vocoder { .. }
                | IrNodeKind::EnsembleChorus { .. }
                | IrNodeKind::Delay { .. }
                | IrNodeKind::Latency { .. }
                | IrNodeKind::SpatialPanner { .. }
                | IrNodeKind::Fof { .. }
                | IrNodeKind::VoiceSynth { .. }
                | IrNodeKind::VocalTract { .. }
                | IrNodeKind::Wavetable { .. }
                | IrNodeKind::GranularOsc { .. }
                | IrNodeKind::FractalOsc { .. }
                | IrNodeKind::PitchTracker { .. }
                | IrNodeKind::PadSynth { .. }
                | IrNodeKind::Fooglers { .. }
                | IrNodeKind::AdditiveOsc { .. }
                | IrNodeKind::FeedbackDelay
        );
        assert_eq!(timing.history > FrameCount::ZERO, keeps_history, "{kind:?}");
    }
    assert_eq!(
        timing_of(
            IrNodeKind::Latency {
                frames: FrameCount::ZERO
            },
            rate
        ),
        NodeTiming::STATELESS,
        "a latency of no frames is a pass-through and declares nothing"
    );
}

#[test]
fn every_declared_control_is_below_the_reserved_floor() {
    // ADR-0058 reserves two control indices to the render loop — a reset and a fade —
    // and a declaration using either would have its control moved by a steal.
    for kind in every_kind() {
        let Some(descriptor) = descriptor(kind) else {
            continue;
        };
        for spec in &descriptor.controls {
            assert!(
                spec.control < kernels::ControlIndex::RESERVED_FLOOR,
                "{kind:?} declares control {:?}, a loop-reserved index",
                spec.control
            );
        }
    }
}

#[test]
fn descriptor_destinations_are_sample_positioned() {
    // `SOUND-INV-021`: a note's magnitudes must be in force at the sample its gate
    // rises. A destination declared at quantum rate could not be — its write would
    // wait for the boundary after the gate — so the pairing is checked rather than
    // remembered. This is the assertion `ControlSpec::magnitude`'s documentation
    // names, and it fails for a kind added with the wrong rate.
    for kind in every_kind() {
        let Some(descriptor) = descriptor(kind) else {
            continue;
        };
        for spec in &descriptor.controls {
            if let Some(magnitude) = spec.magnitude {
                assert_eq!(
                    spec.rate,
                    if matches!(magnitude, NoteMagnitude::Source(_)) {
                        ControlRate::Quantum
                    } else {
                        ControlRate::Sample
                    },
                    "{kind:?} declares a {magnitude} destination at quantum rate, which \
                         cannot be in force at the sample its note's gate rises"
                );
            }
        }
    }
}

#[test]
fn a_playable_kind_declares_no_magnitude_twice() {
    // The renderer writes one control per declared destination, so a kind naming the
    // same control as both a pitch and a velocity destination — or naming one twice —
    // would produce two writes racing for one value with no rule about which wins.
    for kind in every_kind() {
        let Some(descriptor) = descriptor(kind) else {
            continue;
        };
        let mut seen: Vec<ControlIndex> = Vec::new();
        for spec in &descriptor.controls {
            if spec.magnitude.is_some() {
                assert!(
                    !seen.contains(&spec.control),
                    "{kind:?} declares control {:?} as a note destination twice",
                    spec.control
                );
                seen.push(spec.control);
            }
        }
    }
}

#[test]
fn a_declared_payload_never_exceeds_the_record_that_holds_it() {
    // The payload figures are written by hand beside the variants they describe, so
    // they drift when a variant changes — one already did, and a reviewer caught it
    // rather than a test. A payload larger than the record it lives in is that drift
    // made checkable: it cannot be true, and it is what an out-of-date figure looks
    // like when the variant shrank.
    for kind in every_kind() {
        assert!(
            prepared_payload_bytes(kind) <= prepared_bytes_per_node(),
            "{kind:?} declares a prepared payload larger than a whole prepared record"
        );
        assert!(
            state_payload_bytes(kind) <= state_bytes_per_node(),
            "{kind:?} declares a state payload larger than a whole state record"
        );
    }
}

#[test]
fn the_widest_payload_accounts_for_the_record_it_sets() {
    // The other direction: the widest declared payload is what makes the record as
    // wide as it is, so the two may differ only by the discriminant and the padding
    // that follows it. A figure that is far *under* the record is the same drift seen
    // from the other side — a variant grew and its line was not updated.
    let widest = every_kind()
        .into_iter()
        .map(prepared_payload_bytes)
        .max()
        .unwrap_or(0);
    let record = prepared_bytes_per_node();
    assert!(
        record.saturating_sub(widest) <= size_of::<u64>() as u64,
        "the widest declared payload is {widest} bytes and a record is {record}; one of \
             the payload figures is out of date"
    );
}

#[test]
fn only_the_monitor_declares_a_tap_and_a_tap_names_an_output_port() {
    // `SOUND-INV-022`: a declaration is the only source of tap capability, and a tap
    // names a signal point — one of the kind's **output** ports. Every kind but the
    // monitor declares none; the monitor declares exactly one, on its output, carrying
    // audio; and discovery presents the same taps the declaration holds.
    for declared in DECLARED {
        for tap in declared.taps {
            // Port identities are per direction, so the tap's port is looked up among
            // the outputs: a kind with no output of that identity has no such tap.
            assert!(
                declared.ports.iter().any(|port| {
                    port.direction() == PortDirection::Output && port.id() == tap.port
                }),
                "{}'s tap names no output port of its own",
                declared.name
            );
        }
        let expected = if matches!(
            declared.id,
            NodeKindId::Monitor
                | NodeKindId::StereoMonitor
                | NodeKindId::Channel
                | NodeKindId::VoiceOutput
        ) {
            1
        } else {
            0
        };
        assert_eq!(
            declared.taps.len(),
            expected,
            "{} declares {} taps",
            declared.name,
            declared.taps.len()
        );
    }
    assert_eq!(MONITOR.taps[0].data, TapData::Audio);
    for entry in catalog() {
        let declared = DECLARED
            .iter()
            .find(|declared| declared.id == entry.id)
            .expect("every catalog entry is declared");
        assert_eq!(entry.taps.len(), declared.taps.len(), "{}", entry.name);
        for (presented, spec) in entry.taps.iter().zip(declared.taps) {
            assert_eq!(presented.port, spec.port, "{}", entry.name);
            assert_eq!(presented.data, spec.data, "{}", entry.name);
        }
    }
}

#[test]
fn a_declared_control_pairs_its_law_with_its_unit() {
    // `SOUND-INV-023`: one law per parameter, and a law whose arithmetic reads the
    // base in a unit the parameter is not stated in — a semitone offset on a level, a
    // decibel offset on a gate — is a declaration error this holds against every kind.
    // The pairing is the record's: a frequency is semitone-additive, a linear
    // amplitude decibel-additive, a level normalized-additive, and a gate thresholded
    // because the envelope explicitly supports it. A kind declaring a control in a
    // fifth unit extends this table, not the exemptions.
    for declared in DECLARED {
        for spec in declared.controls {
            let expected = match spec.default.unit() {
                ParameterUnit::ScriptScalar(_) => ModulationLaw::PhysicalLinearAdditive,
                ParameterUnit::Hertz => ModulationLaw::SemitoneAdditive,
                ParameterUnit::LinearAmplitude => ModulationLaw::DecibelAdditive,
                ParameterUnit::LinearGain | ParameterUnit::Cents => {
                    ModulationLaw::PhysicalLinearAdditive
                }
                ParameterUnit::NormalizedValue => ModulationLaw::NormalizedAdditive,
                ParameterUnit::BipolarValue => ModulationLaw::BipolarAdditive,
                ParameterUnit::Gate => ModulationLaw::ThresholdedBoolean,
                ParameterUnit::QualityFactor
                | ParameterUnit::Seconds
                | ParameterUnit::DelayTime => ModulationLaw::PhysicalLinearAdditive,
                ParameterUnit::DelayFeedback => ModulationLaw::NormalizedAdditive,
            };
            assert_eq!(
                spec.law,
                expected,
                "{}'s {} is a {:?} parameter under {:?}",
                declared.name,
                spec.name,
                spec.default.unit(),
                spec.law
            );
        }
    }

    // `SOUND-INV-024`: the policy is `None` for a gate and for every sample-positioned
    // destination, whose timing `SOUND-INV-016` owns — a smoothed gate or pitch would
    // land somewhere other than its render position.
    for declared in DECLARED {
        for spec in declared.controls {
            let sample_positioned = matches!(spec.rate, ControlRate::Sample)
                || matches!(spec.default.unit(), ParameterUnit::Gate);
            assert!(
                !sample_positioned || spec.smoothing == Smoothing::None,
                "{}'s {} is sample-positioned and declares smoothing",
                declared.name,
                spec.name
            );
        }
    }

    // And every note destination admits a write: a gate is an override-layer write and a
    // magnitude is one too, so a not-modulatable control can be neither. The compiler
    // refuses a plan whose declaration breaks this; this is what keeps that unreachable.
    for declared in DECLARED {
        for spec in declared.controls {
            let destination =
                spec.magnitude.is_some() || declared.note_control == Some(spec.control);
            assert!(
                !destination || spec.law.admits_writes(),
                "{}'s {} is a note destination that admits no write",
                declared.name,
                spec.name
            );
        }
    }
}
