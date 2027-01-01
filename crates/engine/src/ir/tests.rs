use super::*;
use crate::quantities::SampleRate;

const SOURCE: NodeId = NodeId::new(1);
const OUTPUT: NodeId = NodeId::new(2);

fn sine_plan() -> GraphIr {
    GraphIr::builder()
        .node(
            SOURCE,
            IrNodeKind::Sine {
                frequency: Hertz::new(440.0).expect("a finite test frequency"),
                amplitude: Amplitude::new(0.5).expect("a finite test amplitude"),
            },
            ExecutionScope::Voice,
        )
        .node(OUTPUT, IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (SOURCE, PortId::FIRST),
            (OUTPUT, PortId::FIRST),
            SignalDomain::Audio,
        )
        .build()
        .expect("a source into an output is a readable plan")
}

#[test]
fn an_empty_plan_is_legal() {
    let ir = GraphIr::empty();
    assert!(ir.nodes().is_empty());
    assert!(ir.edges().is_empty());
}

#[test]
fn a_duplicate_node_identity_is_refused() {
    let built = GraphIr::builder()
        .node(SOURCE, IrNodeKind::Silence, ExecutionScope::Global)
        .node(SOURCE, IrNodeKind::Silence, ExecutionScope::Global)
        .build();
    assert_eq!(built, Err(IrError::DuplicateNode { id: SOURCE }));
}

#[test]
fn a_dangling_edge_is_refused_rather_than_ignored() {
    let built = GraphIr::builder()
        .node(SOURCE, IrNodeKind::Silence, ExecutionScope::Global)
        .connect(
            (SOURCE, PortId::FIRST),
            (OUTPUT, PortId::FIRST),
            SignalDomain::Audio,
        )
        .build();
    assert_eq!(
        built,
        Err(IrError::UnknownNode {
            edge: EdgeId::FIRST,
            node: OUTPUT
        })
    );
}

#[test]
fn an_edge_out_of_the_output_node_is_refused() {
    let built = GraphIr::builder()
        .node(SOURCE, IrNodeKind::Silence, ExecutionScope::Global)
        .node(OUTPUT, IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (OUTPUT, PortId::FIRST),
            (SOURCE, PortId::FIRST),
            SignalDomain::Audio,
        )
        .build();
    assert_eq!(
        built,
        Err(IrError::NotASource {
            edge: EdgeId::FIRST,
            node: OUTPUT
        })
    );
}

#[test]
fn memory_aggregates_name_the_node_that_dominates_them() {
    let ir = sine_plan();
    let (mutable, dominant) = ir.mutable_bytes(0, SampleRate::new(48_000.0).expect("a rate"));
    assert!(mutable.get() > 0, "the sine carries phase between quanta");
    assert_eq!(
        dominant,
        IrObject::Node(SOURCE),
        "the only stateful node must be named as the dominant contributor"
    );
}

#[test]
fn fan_out_names_the_port_it_measured() {
    let ir = GraphIr::builder()
        .node(SOURCE, IrNodeKind::Silence, ExecutionScope::Global)
        .node(OUTPUT, IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (SOURCE, PortId::FIRST),
            (OUTPUT, PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (SOURCE, PortId::FIRST),
            (OUTPUT, PortId::new(1)),
            SignalDomain::Audio,
        )
        .build()
        .expect("readable plan");
    let (fan_out, object) = ir.peak_fan_out();
    assert_eq!(fan_out.get(), 2);
    assert_eq!(object, IrObject::Port(SOURCE, PortId::FIRST));
}

#[test]
fn script_work_is_instructions_times_evaluations() {
    let program = IrProgram::new(
        ProgramId::FIRST,
        InstructionCount::measured(100),
        SlotCount::NONE,
        SlotCount::NONE,
        SlotCount::NONE,
        SlotCount::NONE,
        SlotCount::NONE,
        SlotCount::NONE,
        SlotCount::NONE,
        8,
    );
    let ir = GraphIr::builder()
        .declaring(PlanDeclarations {
            programs: vec![program],
            ..PlanDeclarations::default()
        })
        .build()
        .expect("declarations alone are a readable plan");
    let (work, dominant) = ir.script_instructions_per_quantum();
    assert_eq!(work.get(), 800);
    assert_eq!(dominant, IrObject::Program(ProgramId::FIRST));
}

#[test]
fn script_work_survives_a_product_that_would_overflow_a_u32() {
    // Both factors are separately admissible, and their product is not a `u32`.
    // Saturating here would report a trillion instructions as four billion.
    let program = IrProgram::new(
        ProgramId::FIRST,
        InstructionCount::measured(256),
        SlotCount::NONE,
        SlotCount::NONE,
        SlotCount::NONE,
        SlotCount::NONE,
        SlotCount::NONE,
        SlotCount::NONE,
        SlotCount::NONE,
        u32::MAX,
    );
    let ir = GraphIr::builder()
        .declaring(PlanDeclarations {
            programs: vec![program],
            ..PlanDeclarations::default()
        })
        .build()
        .expect("declarations alone are a readable plan");
    let (work, _) = ir.script_instructions_per_quantum();
    assert_eq!(work.get(), 256 * u64::from(u32::MAX));
}

#[test]
fn the_cost_model_reproduces_the_two_figures_the_evidence_states() {
    let ir = GraphIr::builder()
        .declaring(PlanDeclarations {
            // 512 voices, derived from a producer of 512 simultaneous notes.
            note_producers: vec![NoteProducerDeclaration {
                compiled: true,
                simultaneous_notes: HeldNoteCount::measured(512),
                simultaneous_holds: EventCount::NONE,
            }],
            ..PlanDeclarations::default()
        })
        .build()
        .expect("declarations alone are a readable plan");

    // EVD-0003: 512 voices is "about 600 ms of CPU per second of rendered
    // audio" at 44.1 kHz — roughly 60% of one core.
    let at_cd = ir
        .predicted_quantum_cost_ratio(SampleRate::new(44_100.0).expect("valid rate"))
        .expect("the model produces a finite ratio");
    assert!(
        (at_cd.as_f32() - 0.601).abs() < 0.005,
        "expected ~0.601 of budget at 44.1 kHz, got {}",
        at_cd.as_f32()
    );

    // And "about 2.6 s per second of audio" at 192 kHz, which is not real time
    // at all. The same plan, the same counts, four times the cost: this is the
    // asymmetry a frame-based policy would invert.
    let at_high = ir
        .predicted_quantum_cost_ratio(SampleRate::new(192_000.0).expect("valid rate"))
        .expect("the model produces a finite ratio");
    assert!(
        (at_high.as_f32() - 2.617).abs() < 0.01,
        "expected ~2.617 of budget at 192 kHz, got {}",
        at_high.as_f32()
    );
}

#[test]
fn an_empty_plan_predicts_no_cost() {
    let ratio = GraphIr::empty()
        .predicted_quantum_cost_ratio(SampleRate::new(48_000.0).expect("valid rate"))
        .expect("the model produces a finite ratio");
    assert_eq!(ratio.as_f32(), 0.0);
}

#[test]
fn execution_aware_cost_model_distinguishes_unison_filter_drive_oversampling_and_effects() {
    let rate_48 = SampleRate::new(48_000.0).expect("valid rate");
    let rate_96 = SampleRate::new(96_000.0).expect("valid rate");
    let decl = PlanDeclarations {
        note_producers: vec![NoteProducerDeclaration {
            compiled: true,
            simultaneous_notes: HeldNoteCount::measured(8),
            simultaneous_holds: EventCount::NONE,
        }],
        held_notes: HeldNoteCount::measured(8),
        voices_per_instrument: VoiceCount::measured(8),
        ..PlanDeclarations::default()
    };

    let light_osc = crate::voice::OscillatorSettings {
        waveform: crate::voice::Waveform::Sawtooth,
        frequency: Hertz::A4,
        detune: crate::quantities::PitchCents::ZERO,
        octave: crate::quantities::Semitones::ZERO,
        pulse_width: NormalizedValue::new(0.5).expect("valid"),
        level: crate::quantities::Gain::UNITY,
        phase: NormalizedValue::ZERO,
        fm_mode: crate::voice::FmMode::Exponential,
        fm_amount: crate::controller::BipolarValue::MAX,
        unison_voices: crate::voice::OscillatorUnisonCount::ONE,
        unison_detune: crate::quantities::PitchCents::new(10.0).expect("valid"),
        unison_spread: NormalizedValue::new(0.5).expect("valid"),
        unison_phase_random: NormalizedValue::ZERO,
        cross_mod_amount: NormalizedValue::ZERO,
        anti_alias: crate::voice::AntiAliasMode::PolyBlep,
        glide_time: Seconds::ZERO,
        seed: crate::voice::VoiceNoiseSeed::from_identity(1),
    };

    let mut heavy_osc = light_osc;
    heavy_osc.anti_alias = crate::voice::AntiAliasMode::MinBlep;
    heavy_osc.unison_voices = crate::voice::OscillatorUnisonCount::new(5).expect("valid");

    let light_flt = crate::voice::MultimodeFilterSettings {
        mode: crate::voice::FilterMode::Lowpass,
        model: crate::voice::FilterModel::Standard,
        cutoff: Hertz::new(1_000.0).expect("valid"),
        resonance: NormalizedValue::ZERO,
        velocity_sensitivity: NormalizedValue::ZERO,
        key_tracking: NormalizedValue::ZERO,
        drive: crate::quantities::Gain::UNITY,
        envelope_amount: crate::controller::BipolarValue::ZERO,
        cutoff_mod: crate::controller::BipolarValue::ZERO,
        morph: NormalizedValue::ZERO,
    };
    let mut heavy_flt = light_flt;
    heavy_flt.model = crate::voice::FilterModel::Karlsen;
    heavy_flt.drive = crate::quantities::Gain::new(3.0).expect("valid");
    heavy_flt.key_tracking = NormalizedValue::FULL;

    let reverb = crate::inserts::ReverbSettings {
        room_size: NormalizedValue::new(0.5).expect("valid"),
        pre_delay: Seconds::new(0.01).expect("valid"),
        damping: NormalizedValue::new(0.5).expect("valid"),
        width: NormalizedValue::FULL,
        mix: NormalizedValue::new(0.3).expect("valid"),
        decay: NormalizedValue::new(0.5).expect("valid"),
        diffusion: NormalizedValue::new(0.5).expect("valid"),
        low_cut: Hertz::new(80.0).expect("valid"),
    };

    let light = GraphIr::builder()
        .node(
            NodeId::new(1),
            IrNodeKind::Oscillator {
                settings: light_osc,
            },
            ExecutionScope::Voice,
        )
        .node(
            NodeId::new(2),
            IrNodeKind::MultimodeFilter {
                settings: light_flt,
            },
            ExecutionScope::Voice,
        )
        .node(NodeId::new(3), IrNodeKind::Output, ExecutionScope::Global)
        .declaring(decl.clone())
        .build()
        .expect("light graph");

    let heavy = GraphIr::builder()
        .node(
            NodeId::new(1),
            IrNodeKind::Oscillator {
                settings: heavy_osc,
            },
            ExecutionScope::Voice,
        )
        .node(
            NodeId::new(2),
            IrNodeKind::MultimodeFilter {
                settings: heavy_flt,
            },
            ExecutionScope::Voice,
        )
        .node(
            NodeId::new(4),
            IrNodeKind::Reverb { settings: reverb },
            ExecutionScope::Global,
        )
        .node(NodeId::new(3), IrNodeKind::Output, ExecutionScope::Global)
        .declaring(decl.clone())
        .build()
        .expect("heavy graph");

    let oversampled = GraphIr::builder()
        .node(
            NodeId::new(1),
            IrNodeKind::Oscillator {
                settings: light_osc,
            },
            ExecutionScope::Voice,
        )
        .node(
            NodeId::new(2),
            IrNodeKind::MultimodeFilter {
                settings: light_flt,
            },
            ExecutionScope::Voice,
        )
        .node(NodeId::new(3), IrNodeKind::Output, ExecutionScope::Global)
        .instrument_scope(
            ExecutionScope::Voice,
            PreparedTuning::equal_temperament().expect("12-TET"),
            Seconds::ZERO,
            crate::oversampling::InstrumentRate::Quadruple,
        )
        .declaring(decl)
        .build()
        .expect("oversampled graph");

    let light_48 = light
        .predicted_quantum_cost_ratio(rate_48)
        .expect("light ratio")
        .as_f32();
    let light_96 = light
        .predicted_quantum_cost_ratio(rate_96)
        .expect("light 96k ratio")
        .as_f32();
    let heavy_48 = heavy
        .predicted_quantum_cost_ratio(rate_48)
        .expect("heavy ratio")
        .as_f32();
    let over_48 = oversampled
        .predicted_quantum_cost_ratio(rate_48)
        .expect("oversampled ratio")
        .as_f32();

    assert!(
        heavy_48 > light_48 * 3.0,
        "5-lane MinBlep + driven Karlsen + Reverb must predict >3x light graph: light={light_48}, heavy={heavy_48}"
    );
    assert!(
        over_48 > light_48 * 3.0,
        "4x oversampling must scale voice DSP cost: light={light_48}, 4x={over_48}"
    );
    assert!(
        (light_96 - light_48 * 2.0).abs() < 1e-6,
        "HOST-INV-011 sample-rate scaling must remain linear: 48k={light_48}, 96k={light_96}"
    );

    // Polyphonic modulation edges and delayed captures must scale with physical voice width.
    let build_modulated = |voices: u32, with_mod: bool| {
        let mut b = GraphIr::builder()
            .node(
                NodeId::new(1),
                IrNodeKind::Lfo {
                    restart_on_assignment: false,
                    waveform: LfoWaveform::Sine,
                    rate: Hertz::new(2.0).expect("valid"),
                    depth: NormalizedValue::FULL,
                    phase_offset: crate::quantities::PhaseOffset::ZERO,
                    polarity: LfoPolarity::Bipolar,
                    tempo_sync: None,
                    seed: None,
                },
                ExecutionScope::Voice,
            )
            .node(
                NodeId::new(2),
                IrNodeKind::Oscillator {
                    settings: light_osc,
                },
                ExecutionScope::Voice,
            )
            .node(NodeId::new(3), IrNodeKind::Output, ExecutionScope::Global)
            .declaring(PlanDeclarations {
                note_producers: vec![NoteProducerDeclaration {
                    compiled: true,
                    simultaneous_notes: HeldNoteCount::measured(voices),
                    simultaneous_holds: EventCount::NONE,
                }],
                held_notes: HeldNoteCount::measured(voices),
                voices_per_instrument: VoiceCount::measured(voices),
                ..PlanDeclarations::default()
            });
        if with_mod {
            b = b.modulate_with_timing(
                (NodeId::new(1), PortId::FIRST),
                (
                    NodeId::new(2),
                    crate::node::driven::parameter(crate::node::NodeKindId::Oscillator, "level")
                        .expect("level"),
                ),
                ModulationDepth::new(ModulationUnit::Decibels, 0.5).expect("valid"),
                ModulationTiming::PreviousQuantum,
            );
        }
        b.build()
            .expect("modulated graph")
            .predicted_quantum_cost_ratio(rate_48)
            .expect("ratio")
            .as_f32()
    };
    let mod_delta_1v = build_modulated(1, true) - build_modulated(1, false);
    let mod_delta_64v = build_modulated(64, true) - build_modulated(64, false);
    assert!(
        mod_delta_1v > 0.0 && (mod_delta_64v / mod_delta_1v - 64.0).abs() < 0.5,
        "modulation cost delta must scale linearly with physical voices: 1v={mod_delta_1v}, 64v={mod_delta_64v}"
    );
}
