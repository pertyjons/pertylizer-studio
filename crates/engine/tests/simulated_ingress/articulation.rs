//! Queued articulation, glide and vibrato.
use super::*;

#[test]
fn queue_articulated_applies_glide_vibrato_and_polyphonic_legato_without_stealing_other_sources() {
    use perty_engine::{
        articulation::{
            GlideInterpolation, GlideSource, NoteArticulation, NoteGlideIntent, NoteVibratoIntent,
            VibratoShape,
        },
        host::{
            EndpointId,
            input::{InputCapacity, InputLimits, SimulatedNoteInput},
            live::{AuditionId, AuditionOutcome, LiveInputStream},
        },
        quantities::{Hertz, MidiNote, PreparedBytes, Semitones},
        recording::notes::Midi1Input,
    };

    let make_sources = || {
        let mut s0 = SimulatedNoteInput::new(
            EndpointId::new("seq".into()).unwrap(),
            InputLimits {
                cells: InputCapacity::new(8).unwrap(),
                bytes: PreparedBytes::measured(65536),
            },
        )
        .unwrap();
        let mut s1 = SimulatedNoteInput::new(
            EndpointId::new("monitor".into()).unwrap(),
            InputLimits {
                cells: InputCapacity::new(8).unwrap(),
                bytes: PreparedBytes::measured(65536),
            },
        )
        .unwrap();
        [s0.begin().unwrap(), s1.begin().unwrap()]
    };

    // 1. Glide (relative & key) and vibrato alter pitch trajectory deterministically across
    //    varied block partitions compared to unarticulated playback.
    let osc_plan = {
        const OSC: NodeId = NodeId::new(32);
        let ir = GraphIr::builder()
            .node(
                OSC,
                IrNodeKind::Oscillator {
                    settings: perty_engine::voice::OscillatorSettings {
                        waveform: perty_engine::voice::OscillatorWaveform::Sine,
                        frequency: perty_engine::quantities::Hertz::A4,
                        detune: perty_engine::quantities::PitchCents::ZERO,
                        octave: Semitones::ZERO,
                        pulse_width: NormalizedValue::new(0.5).unwrap(),
                        level: perty_engine::quantities::Gain::UNITY,
                        phase: NormalizedValue::ZERO,
                        fm_mode: perty_engine::voice::OscillatorFmMode::Exponential,
                        fm_amount: perty_engine::controller::BipolarValue::ZERO,
                        unison_voices: perty_engine::voice::OscillatorUnisonCount::ONE,
                        unison_detune: perty_engine::quantities::PitchCents::ZERO,
                        unison_spread: NormalizedValue::ZERO,
                        unison_phase_random: NormalizedValue::ZERO,
                        cross_mod_amount: NormalizedValue::ZERO,
                        anti_alias: perty_engine::voice::OscillatorAntiAlias::PolyBlep,
                        glide_time: Seconds::ZERO,
                        seed: perty_engine::voice::VoiceNoiseSeed::from_identity(1),
                    },
                },
                ExecutionScope::Voice,
            )
            .node(
                ENVELOPE,
                IrNodeKind::Envelope {
                    attack: Seconds::ZERO,
                    decay: Seconds::ZERO,
                    sustain: NormalizedValue::FULL,
                    release: Seconds::ZERO,
                    velocity_sensitivity: NormalizedValue::FULL,
                    shaping: perty_engine::voice::EnvelopeShaping::LINEAR,
                },
                ExecutionScope::Voice,
            )
            .node(AMPLIFIER, IrNodeKind::Amplifier, ExecutionScope::Voice)
            .node(OUTPUT, IrNodeKind::Output, ExecutionScope::Global)
            .connect(
                (OSC, PortId::FIRST),
                (AMPLIFIER, PortId::FIRST),
                SignalDomain::Audio,
            )
            .connect(
                (ENVELOPE, PortId::FIRST),
                (AMPLIFIER, perty_engine::node::AMPLIFIER_CONTROL),
                SignalDomain::Control,
            )
            .connect(
                (AMPLIFIER, PortId::FIRST),
                (OUTPUT, PortId::FIRST),
                SignalDomain::Audio,
            )
            .tuning(ExecutionScope::Voice, common::twelve_tet())
            .declaring(live_only(4, 4))
            .build()
            .unwrap();
        common::admit(
            &ir,
            common::profile(TOTAL_FRAMES as u64, ChannelLayout::Mono),
        )
    };
    let render_single = |articulation: NoteArticulation, partition: usize| -> Vec<f32> {
        let sources = make_sources();
        let plan = osc_plan.clone();
        let note = plan.resolve_note(ENVELOPE).unwrap();
        let mut live = LiveInputStream::prepare(
            plan,
            common::profile(TOTAL_FRAMES as u64, ChannelLayout::Mono),
            note,
            &sources,
            EventCount::measured(16),
            PreparedBytes::measured(1_000_000),
        )
        .unwrap();
        live.queue_articulated(
            AuditionId::new(sources[0], 1).unwrap(),
            SampleTime::new(64),
            Midi1Input::from_bytes([0x90, 69, 100]).unwrap(),
            articulation,
        )
        .unwrap();
        live.queue(
            AuditionId::new(sources[0], 2).unwrap(),
            SampleTime::new(2048),
            Midi1Input::from_bytes([0x80, 69, 0]).unwrap(),
        )
        .unwrap();
        let mut pcm = vec![0.0; 2560];
        for block in pcm.chunks_mut(partition) {
            let frames = block.len();
            live.render(AudioBlockMut::new(block, frames, ChannelLayout::Mono).unwrap())
                .unwrap();
        }
        for (_, outcome) in live.outcomes() {
            assert!(matches!(outcome, AuditionOutcome::Executed { .. }));
        }
        assert_eq!(live.holds(), EventCount::NONE);
        pcm
    };

    let dry = render_single(NoteArticulation::NONE, 128);
    let glide_rel = NoteArticulation {
        lane: Default::default(),
        legato: false,
        glide: Some(
            NoteGlideIntent::new(
                GlideSource::Relative(Semitones::new(-12.0).unwrap()),
                Seconds::new(0.03).unwrap(),
                GlideInterpolation::Continuous,
            )
            .unwrap(),
        ),
        vibrato: None,
    };
    let glide_key = NoteArticulation {
        lane: Default::default(),
        legato: false,
        glide: Some(
            NoteGlideIntent::new(
                GlideSource::Key(MidiNote::new(57).unwrap()),
                Seconds::new(0.03).unwrap(),
                GlideInterpolation::Continuous,
            )
            .unwrap(),
        ),
        vibrato: None,
    };
    let vibrato = NoteArticulation {
        lane: Default::default(),
        legato: false,
        glide: None,
        vibrato: Some(
            NoteVibratoIntent::new(
                Semitones::new(1.5).unwrap(),
                Hertz::new(8.0).unwrap(),
                Seconds::ZERO,
                VibratoShape::Sine,
            )
            .unwrap(),
        ),
    };

    let pcm_glide_rel_128 = render_single(glide_rel, 128);
    let pcm_glide_rel_37 = render_single(glide_rel, 37);
    let pcm_glide_key = render_single(glide_key, 128);
    let pcm_vibrato_128 = render_single(vibrato, 128);
    let pcm_vibrato_37 = render_single(vibrato, 37);

    assert_eq!(pcm_glide_rel_128, pcm_glide_rel_37);
    assert_eq!(pcm_vibrato_128, pcm_vibrato_37);
    assert_ne!(dry, pcm_glide_rel_128, "relative glide must alter pitch");
    assert_ne!(dry, pcm_vibrato_128, "vibrato must modulate pitch");
    // In 12-TET, -12 semitones from A4 (69) equals key A3 (57).
    let max_diff = pcm_glide_rel_128
        .iter()
        .zip(&pcm_glide_key)
        .map(|(a, b)| (a - b).abs())
        .fold(0.0f32, f32::max);
    assert!(
        max_diff < 1e-5,
        "Key(57) and Relative(-12) to key 69 must match in 12-TET, max diff = {max_diff}"
    );

    // 2. Per-note legato on a Polyphonic target continues the same-source predecessor without
    //    retriggering a slow attack envelope, returns Executed on predecessor release, and
    //    never steals a voice held on a second source.
    let slow_attack_plan = {
        let ir = GraphIr::builder()
            .node(
                SOURCE,
                IrNodeKind::Constant {
                    level: Amplitude::new(1.0).unwrap(),
                },
                ExecutionScope::Voice,
            )
            .node(
                ENVELOPE,
                IrNodeKind::Envelope {
                    attack: Seconds::new(0.05).unwrap(), // ~2400 frames at 48 kHz
                    decay: Seconds::ZERO,
                    sustain: NormalizedValue::FULL,
                    release: Seconds::ZERO,
                    velocity_sensitivity: NormalizedValue::FULL,
                    shaping: perty_engine::voice::EnvelopeShaping::LINEAR,
                },
                ExecutionScope::Voice,
            )
            .node(AMPLIFIER, IrNodeKind::Amplifier, ExecutionScope::Voice)
            .node(OUTPUT, IrNodeKind::Output, ExecutionScope::Global)
            .connect(
                (SOURCE, PortId::FIRST),
                (AMPLIFIER, PortId::FIRST),
                SignalDomain::Audio,
            )
            .connect(
                (ENVELOPE, PortId::FIRST),
                (AMPLIFIER, perty_engine::node::AMPLIFIER_CONTROL),
                SignalDomain::Control,
            )
            .connect(
                (AMPLIFIER, PortId::FIRST),
                (OUTPUT, PortId::FIRST),
                SignalDomain::Audio,
            )
            .tuning(ExecutionScope::Voice, common::twelve_tet())
            .declaring(live_only(4, 4))
            .build()
            .unwrap();
        common::admit(
            &ir,
            common::profile(TOTAL_FRAMES as u64, ChannelLayout::Mono),
        )
    };

    let render_phrase = |legato: bool, with_monitor: bool| -> (Vec<f32>, Vec<AuditionOutcome>) {
        let sources = make_sources();
        let note = slow_attack_plan.resolve_note(ENVELOPE).unwrap();
        let mut live = LiveInputStream::prepare(
            slow_attack_plan.clone(),
            common::profile(TOTAL_FRAMES as u64, ChannelLayout::Mono),
            note,
            &sources,
            EventCount::measured(16),
            PreparedBytes::measured(1_000_000),
        )
        .unwrap();
        if with_monitor {
            // Monitor holds a separate note across the entire phrase on source 1.
            live.queue(
                AuditionId::new(sources[1], 1).unwrap(),
                SampleTime::new(64),
                Midi1Input::from_bytes([0x90, 48, 127]).unwrap(),
            )
            .unwrap();
        }
        // Source 0 plays note 1 [64, 3000) and note 2 [3000, 3800) abutting.
        live.queue(
            AuditionId::new(sources[0], 1).unwrap(),
            SampleTime::new(64),
            Midi1Input::from_bytes([0x90, 60, 127]).unwrap(),
        )
        .unwrap();
        if legato {
            // Legato NoteOn before predecessor release at the exact same sample 3000.
            live.queue_articulated(
                AuditionId::new(sources[0], 2).unwrap(),
                SampleTime::new(3000),
                Midi1Input::from_bytes([0x90, 64, 127]).unwrap(),
                NoteArticulation {
                    lane: Default::default(),
                    legato: true,
                    glide: None,
                    vibrato: None,
                },
            )
            .unwrap();
            live.queue(
                AuditionId::new(sources[0], 3).unwrap(),
                SampleTime::new(3000),
                Midi1Input::from_bytes([0x80, 60, 0]).unwrap(),
            )
            .unwrap();
        } else {
            live.queue(
                AuditionId::new(sources[0], 2).unwrap(),
                SampleTime::new(3000),
                Midi1Input::from_bytes([0x80, 60, 0]).unwrap(),
            )
            .unwrap();
            live.queue(
                AuditionId::new(sources[0], 3).unwrap(),
                SampleTime::new(3000),
                Midi1Input::from_bytes([0x90, 64, 127]).unwrap(),
            )
            .unwrap();
        }
        live.queue(
            AuditionId::new(sources[0], 4).unwrap(),
            SampleTime::new(3800),
            Midi1Input::from_bytes([0x80, 64, 0]).unwrap(),
        )
        .unwrap();
        if with_monitor {
            live.queue(
                AuditionId::new(sources[1], 2).unwrap(),
                SampleTime::new(3900),
                Midi1Input::from_bytes([0x80, 48, 0]).unwrap(),
            )
            .unwrap();
        }
        let mut pcm = vec![0.0; 4096];
        for block in pcm.chunks_mut(128) {
            let frames = block.len();
            live.render(AudioBlockMut::new(block, frames, ChannelLayout::Mono).unwrap())
                .unwrap();
        }
        assert_eq!(live.holds(), EventCount::NONE);
        let outcomes = live.outcomes().map(|(_, o)| o).collect();
        (pcm, outcomes)
    };

    let (legato_pcm, legato_outcomes) = render_phrase(true, false);
    let (retrig_pcm, retrig_outcomes) = render_phrase(false, false);
    assert!(
        legato_outcomes
            .iter()
            .all(|o| matches!(o, AuditionOutcome::Executed { .. })),
        "legato predecessor release must return Executed, got {legato_outcomes:?}"
    );
    assert!(
        retrig_outcomes
            .iter()
            .all(|o| matches!(o, AuditionOutcome::Executed { .. }))
    );
    // Just after sample 3000 (at sample 3064), legato stays at full sustain (~1.0), whereas
    // non-legato restarts its 2400-frame attack ramp from ~0.0.
    assert!(
        legato_pcm[3064] > 0.95,
        "legato must continue sustain without retriggering attack: {}",
        legato_pcm[3064]
    );
    assert!(
        retrig_pcm[3064] < 0.1,
        "non-legato must restart attack ramp: {}",
        retrig_pcm[3064]
    );

    // Monitor isolation: while source 1 holds a voice, source 0's legato phrase must keep
    // BOTH voices sounding (sum ~2.0 after attack) and source 1 remains sounding until 3900!
    let (mon_pcm, mon_outcomes) = render_phrase(true, true);
    assert!(
        mon_outcomes
            .iter()
            .all(|o| matches!(o, AuditionOutcome::Executed { .. })),
        "monitor + legato must all execute cleanly, got {mon_outcomes:?}"
    );
    assert!(
        mon_pcm[3064] > 1.9,
        "sequenced legato must not steal monitor voice: {}",
        mon_pcm[3064]
    );
    assert!(
        mon_pcm[3850] > 0.95,
        "monitor voice must stay sounding after sequenced phrase ends: {}",
        mon_pcm[3850]
    );
    assert!(
        mon_pcm[3900 + 63] > 0.95,
        "monitor voice must stay sounding right up to its sample-exact release"
    );
    assert_eq!(mon_pcm[3900 + 64], 0.0);

    // 3. Polyphonic per-note legato with sustain pedal held: predecessor release clears its
    //    transferred cell cleanly, and sustain lift releases the continuing legato voice.
    {
        let sources = make_sources();
        let note = slow_attack_plan.resolve_note(ENVELOPE).unwrap();
        let mut live = LiveInputStream::prepare(
            slow_attack_plan.clone(),
            common::profile(TOTAL_FRAMES as u64, ChannelLayout::Mono),
            note,
            &sources,
            EventCount::measured(16),
            PreparedBytes::measured(1_000_000),
        )
        .unwrap();
        // Sustain down, note 1 on, legato note 2 on, note 1 off, note 2 off, sustain up.
        live.queue(
            AuditionId::new(sources[0], 1).unwrap(),
            SampleTime::new(32),
            Midi1Input::from_bytes([0xB0, 64, 127]).unwrap(),
        )
        .unwrap();
        live.queue(
            AuditionId::new(sources[0], 2).unwrap(),
            SampleTime::new(64),
            Midi1Input::from_bytes([0x90, 60, 127]).unwrap(),
        )
        .unwrap();
        live.queue_articulated(
            AuditionId::new(sources[0], 3).unwrap(),
            SampleTime::new(3000),
            Midi1Input::from_bytes([0x90, 64, 127]).unwrap(),
            NoteArticulation {
                lane: Default::default(),
                legato: true,
                glide: None,
                vibrato: None,
            },
        )
        .unwrap();
        live.queue(
            AuditionId::new(sources[0], 4).unwrap(),
            SampleTime::new(3000),
            Midi1Input::from_bytes([0x80, 60, 0]).unwrap(),
        )
        .unwrap();
        live.queue(
            AuditionId::new(sources[0], 5).unwrap(),
            SampleTime::new(3400),
            Midi1Input::from_bytes([0x80, 64, 0]).unwrap(),
        )
        .unwrap();
        live.queue(
            AuditionId::new(sources[0], 6).unwrap(),
            SampleTime::new(3800),
            Midi1Input::from_bytes([0xB0, 64, 0]).unwrap(),
        )
        .unwrap();
        let mut pcm = vec![0.0; 4096];
        for block in pcm.chunks_mut(128) {
            let frames = block.len();
            live.render(AudioBlockMut::new(block, frames, ChannelLayout::Mono).unwrap())
                .unwrap();
        }
        assert_eq!(live.holds(), EventCount::NONE);
        assert!(
            live.outcomes()
                .all(|(_, o)| matches!(o, AuditionOutcome::Executed { .. }))
        );
        // Voice stays sustained through 3400..3800 because pedal is down, then drops at 3800+64.
        assert!(pcm[3600] > 0.95);
        assert_eq!(pcm[3800 + 64], 0.0);
    }

    // 4. Unison target + per-note legato continues the active voice without envelope retrigger.
    {
        let unison_plan = {
            let ir = GraphIr::builder()
                .node(
                    SOURCE,
                    IrNodeKind::Constant {
                        level: Amplitude::new(1.0).unwrap(),
                    },
                    ExecutionScope::Voice,
                )
                .node(
                    ENVELOPE,
                    IrNodeKind::Envelope {
                        attack: Seconds::new(0.05).unwrap(),
                        decay: Seconds::ZERO,
                        sustain: NormalizedValue::FULL,
                        release: Seconds::ZERO,
                        velocity_sensitivity: NormalizedValue::FULL,
                        shaping: perty_engine::voice::EnvelopeShaping::LINEAR,
                    },
                    ExecutionScope::Voice,
                )
                .node(AMPLIFIER, IrNodeKind::Amplifier, ExecutionScope::Voice)
                .node(OUTPUT, IrNodeKind::Output, ExecutionScope::Global)
                .connect(
                    (SOURCE, PortId::FIRST),
                    (AMPLIFIER, PortId::FIRST),
                    SignalDomain::Audio,
                )
                .connect(
                    (ENVELOPE, PortId::FIRST),
                    (AMPLIFIER, perty_engine::node::AMPLIFIER_CONTROL),
                    SignalDomain::Control,
                )
                .connect(
                    (AMPLIFIER, PortId::FIRST),
                    (OUTPUT, PortId::FIRST),
                    SignalDomain::Audio,
                )
                .instrument_performance(
                    ExecutionScope::Voice,
                    common::twelve_tet(),
                    Seconds::ZERO,
                    perty_engine::oversampling::InstrumentRate::Base,
                    perty_engine::ir::VoiceAllocation::Unison(
                        perty_engine::ir::UnisonSettings::new(
                            perty_engine::quantities::PitchCents::ZERO,
                            NormalizedValue::ZERO,
                        ),
                    ),
                )
                .declaring(live_only(4, 4))
                .build()
                .unwrap();
            common::admit(
                &ir,
                common::profile(TOTAL_FRAMES as u64, ChannelLayout::Mono),
            )
        };
        let sources = make_sources();
        let note = unison_plan.resolve_note(ENVELOPE).unwrap();
        let mut live = LiveInputStream::prepare(
            unison_plan,
            common::profile(TOTAL_FRAMES as u64, ChannelLayout::Mono),
            note,
            &sources,
            EventCount::measured(16),
            PreparedBytes::measured(1_000_000),
        )
        .unwrap();
        live.queue(
            AuditionId::new(sources[0], 1).unwrap(),
            SampleTime::new(64),
            Midi1Input::from_bytes([0x90, 60, 127]).unwrap(),
        )
        .unwrap();
        live.queue_articulated(
            AuditionId::new(sources[0], 2).unwrap(),
            SampleTime::new(3000),
            Midi1Input::from_bytes([0x90, 67, 127]).unwrap(),
            NoteArticulation {
                lane: Default::default(),
                legato: true,
                glide: None,
                vibrato: None,
            },
        )
        .unwrap();
        live.queue(
            AuditionId::new(sources[0], 3).unwrap(),
            SampleTime::new(3000),
            Midi1Input::from_bytes([0x80, 60, 0]).unwrap(),
        )
        .unwrap();
        live.queue(
            AuditionId::new(sources[0], 4).unwrap(),
            SampleTime::new(3800),
            Midi1Input::from_bytes([0x80, 67, 0]).unwrap(),
        )
        .unwrap();
        let mut pcm = vec![0.0; 4096];
        for block in pcm.chunks_mut(128) {
            let frames = block.len();
            live.render(AudioBlockMut::new(block, frames, ChannelLayout::Mono).unwrap())
                .unwrap();
        }
        assert_eq!(live.holds(), EventCount::NONE);
        assert!(
            live.outcomes()
                .all(|(_, o)| matches!(o, AuditionOutcome::Executed { .. }))
        );
        assert!(
            pcm[3064] > 0.95,
            "Unison + per-note legato must continue sustain without retriggering attack: {}",
            pcm[3064]
        );
        assert_eq!(pcm[3800 + 64], 0.0);
    }

    // 5. Simultaneous polyphonic legato notes match predecessors one-to-one (and start
    //    distinct voices from silence) instead of collapsing onto a same-sample sibling.
    {
        let sources = make_sources();
        let note = slow_attack_plan.resolve_note(ENVELOPE).unwrap();
        let mut live = LiveInputStream::prepare(
            slow_attack_plan.clone(),
            common::profile(TOTAL_FRAMES as u64, ChannelLayout::Mono),
            note,
            &sources,
            EventCount::measured(16),
            PreparedBytes::measured(1_000_000),
        )
        .unwrap();
        let legato_only = NoteArticulation {
            lane: Default::default(),
            legato: true,
            glide: None,
            vibrato: None,
        };
        // Start TWO simultaneous legato notes from silence at sample 64.
        live.queue_articulated(
            AuditionId::new(sources[0], 1).unwrap(),
            SampleTime::new(64),
            Midi1Input::from_bytes([0x90, 60, 127]).unwrap(),
            legato_only,
        )
        .unwrap();
        live.queue_articulated(
            AuditionId::new(sources[0], 2).unwrap(),
            SampleTime::new(64),
            Midi1Input::from_bytes([0x90, 64, 127]).unwrap(),
            legato_only,
        )
        .unwrap();
        // Transition to TWO simultaneous legato notes at sample 3000, abutting releases of [60, 64].
        live.queue_articulated(
            AuditionId::new(sources[0], 3).unwrap(),
            SampleTime::new(3000),
            Midi1Input::from_bytes([0x90, 62, 127]).unwrap(),
            legato_only,
        )
        .unwrap();
        live.queue_articulated(
            AuditionId::new(sources[0], 4).unwrap(),
            SampleTime::new(3000),
            Midi1Input::from_bytes([0x90, 67, 127]).unwrap(),
            legato_only,
        )
        .unwrap();
        live.queue(
            AuditionId::new(sources[0], 5).unwrap(),
            SampleTime::new(3000),
            Midi1Input::from_bytes([0x80, 60, 0]).unwrap(),
        )
        .unwrap();
        live.queue(
            AuditionId::new(sources[0], 6).unwrap(),
            SampleTime::new(3000),
            Midi1Input::from_bytes([0x80, 64, 0]).unwrap(),
        )
        .unwrap();
        live.queue(
            AuditionId::new(sources[0], 7).unwrap(),
            SampleTime::new(3800),
            Midi1Input::from_bytes([0x80, 62, 0]).unwrap(),
        )
        .unwrap();
        live.queue(
            AuditionId::new(sources[0], 8).unwrap(),
            SampleTime::new(3800),
            Midi1Input::from_bytes([0x80, 67, 0]).unwrap(),
        )
        .unwrap();
        let mut pcm = vec![0.0; 4096];
        for block in pcm.chunks_mut(128) {
            let frames = block.len();
            live.render(AudioBlockMut::new(block, frames, ChannelLayout::Mono).unwrap())
                .unwrap();
        }
        assert_eq!(live.holds(), EventCount::NONE);
        assert!(
            live.outcomes()
                .all(|(_, o)| matches!(o, AuditionOutcome::Executed { .. }))
        );
        // Both initial legato notes must sound (sum ~2.0 after attack) AND both successor
        // legato notes must inherit the two voices cleanly without collapsing to 1.0!
        assert!(
            pcm[2900] > 1.9,
            "two simultaneous legato notes from silence must sound two voices: {}",
            pcm[2900]
        );
        assert!(
            pcm[3064] > 1.9,
            "two simultaneous legato successors must inherit two voices one-to-one: {}",
            pcm[3064]
        );
        assert_eq!(pcm[3800 + 64], 0.0);
    }

    // 6. Mono last-key recall preserves the original held note's per-note vibrato.
    {
        let mono_osc_plan = {
            const OSC: NodeId = NodeId::new(33);
            let ir = GraphIr::builder()
                .node(
                    OSC,
                    IrNodeKind::Oscillator {
                        settings: perty_engine::voice::OscillatorSettings {
                            waveform: perty_engine::voice::OscillatorWaveform::Sine,
                            frequency: perty_engine::quantities::Hertz::A4,
                            detune: perty_engine::quantities::PitchCents::ZERO,
                            octave: Semitones::ZERO,
                            pulse_width: NormalizedValue::new(0.5).unwrap(),
                            level: perty_engine::quantities::Gain::UNITY,
                            phase: NormalizedValue::ZERO,
                            fm_mode: perty_engine::voice::OscillatorFmMode::Exponential,
                            fm_amount: perty_engine::controller::BipolarValue::ZERO,
                            unison_voices: perty_engine::voice::OscillatorUnisonCount::ONE,
                            unison_detune: perty_engine::quantities::PitchCents::ZERO,
                            unison_spread: NormalizedValue::ZERO,
                            unison_phase_random: NormalizedValue::ZERO,
                            cross_mod_amount: NormalizedValue::ZERO,
                            anti_alias: perty_engine::voice::OscillatorAntiAlias::PolyBlep,
                            glide_time: Seconds::ZERO,
                            seed: perty_engine::voice::VoiceNoiseSeed::from_identity(1),
                        },
                    },
                    ExecutionScope::Voice,
                )
                .node(
                    ENVELOPE,
                    IrNodeKind::Envelope {
                        attack: Seconds::ZERO,
                        decay: Seconds::ZERO,
                        sustain: NormalizedValue::FULL,
                        release: Seconds::ZERO,
                        velocity_sensitivity: NormalizedValue::FULL,
                        shaping: perty_engine::voice::EnvelopeShaping::LINEAR,
                    },
                    ExecutionScope::Voice,
                )
                .node(AMPLIFIER, IrNodeKind::Amplifier, ExecutionScope::Voice)
                .node(OUTPUT, IrNodeKind::Output, ExecutionScope::Global)
                .connect(
                    (OSC, PortId::FIRST),
                    (AMPLIFIER, PortId::FIRST),
                    SignalDomain::Audio,
                )
                .connect(
                    (ENVELOPE, PortId::FIRST),
                    (AMPLIFIER, perty_engine::node::AMPLIFIER_CONTROL),
                    SignalDomain::Control,
                )
                .connect(
                    (AMPLIFIER, PortId::FIRST),
                    (OUTPUT, PortId::FIRST),
                    SignalDomain::Audio,
                )
                .instrument_performance(
                    ExecutionScope::Voice,
                    common::twelve_tet(),
                    Seconds::ZERO,
                    perty_engine::oversampling::InstrumentRate::Base,
                    perty_engine::ir::VoiceAllocation::Mono,
                )
                .declaring(live_only(4, 4))
                .build()
                .unwrap();
            common::admit(
                &ir,
                common::profile(TOTAL_FRAMES as u64, ChannelLayout::Mono),
            )
        };
        let render_recall = |first_art: NoteArticulation| -> Vec<f32> {
            let sources = make_sources();
            let note = mono_osc_plan.resolve_note(ENVELOPE).unwrap();
            let mut live = LiveInputStream::prepare(
                mono_osc_plan.clone(),
                common::profile(TOTAL_FRAMES as u64, ChannelLayout::Mono),
                note,
                &sources,
                EventCount::measured(16),
                PreparedBytes::measured(1_000_000),
            )
            .unwrap();
            // Hold key 60 (with or without vibrato), interrupt with key 67 [512, 1024),
            // then recall key 60 for [1024, 3072).
            live.queue_articulated(
                AuditionId::new(sources[0], 1).unwrap(),
                SampleTime::new(64),
                Midi1Input::from_bytes([0x90, 60, 127]).unwrap(),
                first_art,
            )
            .unwrap();
            live.queue(
                AuditionId::new(sources[0], 2).unwrap(),
                SampleTime::new(512),
                Midi1Input::from_bytes([0x90, 67, 127]).unwrap(),
            )
            .unwrap();
            live.queue(
                AuditionId::new(sources[0], 3).unwrap(),
                SampleTime::new(1024),
                Midi1Input::from_bytes([0x80, 67, 0]).unwrap(),
            )
            .unwrap();
            live.queue(
                AuditionId::new(sources[0], 4).unwrap(),
                SampleTime::new(3072),
                Midi1Input::from_bytes([0x80, 60, 0]).unwrap(),
            )
            .unwrap();
            let mut pcm = vec![0.0; 3584];
            for block in pcm.chunks_mut(128) {
                let frames = block.len();
                live.render(AudioBlockMut::new(block, frames, ChannelLayout::Mono).unwrap())
                    .unwrap();
            }
            assert_eq!(live.holds(), EventCount::NONE);
            pcm
        };
        let dry_recall = render_recall(NoteArticulation::NONE);
        let vib_recall = render_recall(vibrato);
        assert_ne!(
            &dry_recall[1200..3000],
            &vib_recall[1200..3000],
            "recalled mono note must retain its original per-note vibrato"
        );
    }

    // 7. Polyphonic legato ranks predecessors by pitch distance before recency:
    //    with key 60 (earlier) and key 72 (more recent) both held, legato key 61 must
    //    take key 60's voice (dist 1 < dist 11), so releasing key 60 leaves BOTH voices
    //    (72 and 61) sounding (sum ~2.0) instead of silencing key 60!
    {
        let sources = make_sources();
        let note = slow_attack_plan.resolve_note(ENVELOPE).unwrap();
        let mut live = LiveInputStream::prepare(
            slow_attack_plan.clone(),
            common::profile(TOTAL_FRAMES as u64, ChannelLayout::Mono),
            note,
            &sources,
            EventCount::measured(16),
            PreparedBytes::measured(1_000_000),
        )
        .unwrap();
        let id_60 = AuditionId::new(sources[0], 1).unwrap();
        let id_72 = AuditionId::new(sources[0], 2).unwrap();
        let id_61 = AuditionId::new(sources[0], 3).unwrap();
        live.queue(
            id_60,
            SampleTime::new(64),
            Midi1Input::from_bytes([0x90, 60, 127]).unwrap(),
        )
        .unwrap();
        live.queue(
            id_72,
            SampleTime::new(128),
            Midi1Input::from_bytes([0x90, 72, 127]).unwrap(),
        )
        .unwrap();
        live.queue_articulated(
            id_61,
            SampleTime::new(2600),
            Midi1Input::from_bytes([0x90, 61, 127]).unwrap(),
            NoteArticulation {
                lane: Default::default(),
                legato: true,
                glide: None,
                vibrato: None,
            },
        )
        .unwrap();
        live.queue_release_for(
            AuditionId::new(sources[0], 4).unwrap(),
            SampleTime::new(2800),
            Midi1Input::from_bytes([0x80, 60, 0]).unwrap(),
            id_60,
        )
        .unwrap();
        live.queue_release_for(
            AuditionId::new(sources[0], 5).unwrap(),
            SampleTime::new(3400),
            Midi1Input::from_bytes([0x80, 72, 0]).unwrap(),
            id_72,
        )
        .unwrap();
        live.queue_release_for(
            AuditionId::new(sources[0], 6).unwrap(),
            SampleTime::new(3800),
            Midi1Input::from_bytes([0x80, 61, 0]).unwrap(),
            id_61,
        )
        .unwrap();
        let mut pcm = vec![0.0; 4096];
        for block in pcm.chunks_mut(128) {
            let frames = block.len();
            live.render(AudioBlockMut::new(block, frames, ChannelLayout::Mono).unwrap())
                .unwrap();
        }
        assert_eq!(live.holds(), EventCount::NONE);
        assert!(
            live.outcomes()
                .all(|(_, o)| matches!(o, AuditionOutcome::Executed { .. }))
        );
        // After releasing key 60 at 2800, BOTH 72 and 61 must still be sounding (~2.0).
        assert!(
            pcm[3000] > 1.9,
            "key 61 must have taken key 60's voice (nearest pitch), keeping 2 voices after releasing 60: {}",
            pcm[3000]
        );
        // After releasing key 72 at 3400, key 61 stays sounding (~1.0), then ends at 3800+64.
        assert!(pcm[3600] > 0.95 && pcm[3600] < 1.05);
        assert_eq!(pcm[3800 + 64], 0.0);
    }

    // 8. Overlapping same-key legato notes with occurrence-specific release (`queue_release_for`):
    //    A = [64, 3800) key 60, B = [2600, 3000) key 60 legato -> releasing B at 3000 ends the
    //    transferred voice immediately at 3000+64 rather than hanging until A's release at 3800!
    {
        let sources = make_sources();
        let note = slow_attack_plan.resolve_note(ENVELOPE).unwrap();
        let mut live = LiveInputStream::prepare(
            slow_attack_plan.clone(),
            common::profile(TOTAL_FRAMES as u64, ChannelLayout::Mono),
            note,
            &sources,
            EventCount::measured(16),
            PreparedBytes::measured(1_000_000),
        )
        .unwrap();
        let id_a = AuditionId::new(sources[0], 1).unwrap();
        let id_b = AuditionId::new(sources[0], 2).unwrap();
        live.queue(
            id_a,
            SampleTime::new(64),
            Midi1Input::from_bytes([0x90, 60, 127]).unwrap(),
        )
        .unwrap();
        live.queue_articulated(
            id_b,
            SampleTime::new(2600),
            Midi1Input::from_bytes([0x90, 60, 127]).unwrap(),
            NoteArticulation {
                lane: Default::default(),
                legato: true,
                glide: None,
                vibrato: None,
            },
        )
        .unwrap();
        live.queue_release_for(
            AuditionId::new(sources[0], 3).unwrap(),
            SampleTime::new(3000),
            Midi1Input::from_bytes([0x80, 60, 0]).unwrap(),
            id_b,
        )
        .unwrap();
        live.queue_release_for(
            AuditionId::new(sources[0], 4).unwrap(),
            SampleTime::new(3800),
            Midi1Input::from_bytes([0x80, 60, 0]).unwrap(),
            id_a,
        )
        .unwrap();
        let mut pcm = vec![0.0; 4096];
        for block in pcm.chunks_mut(128) {
            let frames = block.len();
            live.render(AudioBlockMut::new(block, frames, ChannelLayout::Mono).unwrap())
                .unwrap();
        }
        assert_eq!(live.holds(), EventCount::NONE);
        assert!(
            live.outcomes()
                .all(|(_, o)| matches!(o, AuditionOutcome::Executed { .. }))
        );
        assert!(pcm[2900] > 0.95);
        assert_eq!(
            pcm[3000 + 64],
            0.0,
            "releasing overlapping same-key legato successor B must end the voice at 3000+64"
        );
    }
}

#[test]
fn queue_articulated_refuses_absolute_key_glide_on_unpitched_plan_without_consuming_serial() {
    use perty_engine::{
        articulation::{
            ArticulationError, GlideInterpolation, GlideSource, NoteArticulation, NoteGlideIntent,
        },
        host::{
            EndpointId,
            input::{InputCapacity, InputLimits, SimulatedNoteInput},
            live::{AuditionId, LiveInputError, LiveInputStream},
        },
        quantities::{MidiNote, PreparedBytes},
        recording::notes::Midi1Input,
    };
    let mut input = SimulatedNoteInput::new(
        EndpointId::new("unpitched".into()).unwrap(),
        InputLimits {
            cells: InputCapacity::new(4).unwrap(),
            bytes: PreparedBytes::measured(65536),
        },
    )
    .unwrap();
    let source = input.begin().unwrap();
    let plan = plan(); // gated_constant has no scope tuning
    let note = plan.resolve_note(ENVELOPE).unwrap();
    let mut live = LiveInputStream::prepare(
        plan,
        common::profile(TOTAL_FRAMES as u64, ChannelLayout::Mono),
        note,
        &[source],
        EventCount::measured(8),
        PreparedBytes::measured(1_000_000),
    )
    .unwrap();
    let invalid = NoteArticulation {
        lane: Default::default(),
        legato: false,
        glide: Some(
            NoteGlideIntent::new(
                GlideSource::Key(MidiNote::new(60).unwrap()),
                Seconds::new(0.05).unwrap(),
                GlideInterpolation::Continuous,
            )
            .unwrap(),
        ),
        vibrato: None,
    };
    let err = live
        .queue_articulated(
            AuditionId::new(source, 1).unwrap(),
            SampleTime::new(64),
            Midi1Input::from_bytes([0x90, 64, 100]).unwrap(),
            invalid,
        )
        .expect_err("unpitched plan must refuse absolute-key glide");
    assert!(matches!(
        err,
        LiveInputError::Articulation(ArticulationError::UnpitchedGlideSource)
    ));
    // Serial 1 was NOT consumed by the refused call, so queueing serial 1 with valid input succeeds.
    live.queue(
        AuditionId::new(source, 1).unwrap(),
        SampleTime::new(64),
        Midi1Input::from_bytes([0x90, 64, 100]).unwrap(),
    )
    .expect("refused articulation must not advance source serial");
}
