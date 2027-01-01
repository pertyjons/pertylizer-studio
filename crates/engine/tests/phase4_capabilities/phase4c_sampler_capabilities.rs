use super::*;
use perty_engine::{
    controller::BipolarValue,
    ir::{NoteProducerDeclaration, PlanDeclarations},
    node::{SAMPLER_OUT_L, SAMPLER_OUT_R},
    quantities::{Amplitude, EventCount, HeldNoteCount, Velocity, VoiceCount},
    render::AudioBlockMut,
    sample::{
        LoopRegion, PitchTracking, PlayDirection, PlaybackRegion, PreparedSample, SampleError,
        SampleFrame, SampleMap, SampleMapRef, SampleRef, SampleZone, SamplerPlayMode,
    },
    schedule::{AdmittedCompiledStream, CompiledEventScheduler, CompiledPayload, PlanEvent},
    stream::StreamControl,
    time::{SampleTime, StreamAnchor},
};

fn sampler_declarations() -> PlanDeclarations {
    PlanDeclarations {
        voices_per_instrument: VoiceCount::measured(2),
        held_notes: HeldNoteCount::measured(2),
        note_producers: vec![NoteProducerDeclaration {
            compiled: true,
            simultaneous_notes: HeldNoteCount::measured(2),
            simultaneous_holds: EventCount::NONE,
        }],
        ..PlanDeclarations::default()
    }
}

/// Renders a `NoteSampler` returning `(mono_out, left_out, right_out)` frames with zero allocs.
fn render_note_sampler_stereo_and_mono(
    sample: PreparedSample,
    zone: SampleZone,
    play_mode: SamplerPlayMode,
    direction: PlayDirection,
    note: u8,
    frames: usize,
) -> (Vec<f32>, Vec<f32>, Vec<f32>) {
    let rate = sample.rate();
    let profile = HostProfile::harness(rate, FrameCount::new(64), ChannelLayout::Stereo)
        .expect("host profile");

    // 1. Stereo auxiliary graph: `SAMPLER_OUT_L` hard-left + `SAMPLER_OUT_R` hard-right -> Output.
    let stereo_ir = GraphIr::builder()
        .declaring(sampler_declarations())
        .sample(sample.clone())
        .sample_map(SampleMap::new(vec![zone]))
        .node(
            NodeId::new(1),
            IrNodeKind::NoteSampler {
                map: SampleMapRef::new(0),
                level: perty_engine::quantities::Gain::UNITY,
                velocity_sensitivity: NormalizedValue::ZERO,
                start_offset: NormalizedValue::ZERO,
                play_mode,
                direction,
                pitch_tracking: PitchTracking::Follow,
                fine_tune: perty_engine::quantities::Cents::ZERO,
            },
            ExecutionScope::Voice,
        )
        .node(
            NodeId::new(2),
            IrNodeKind::Balance {
                level: Amplitude::new(std::f32::consts::FRAC_1_SQRT_2).unwrap(),
                pan: BipolarValue::new(-1.0).unwrap(),
                muted: false,
            },
            ExecutionScope::Global,
        )
        .node(
            NodeId::new(3),
            IrNodeKind::Balance {
                level: Amplitude::new(std::f32::consts::FRAC_1_SQRT_2).unwrap(),
                pan: BipolarValue::new(1.0).unwrap(),
                muted: false,
            },
            ExecutionScope::Global,
        )
        .node(NodeId::new(4), IrNodeKind::Mix, ExecutionScope::Global)
        .node(NodeId::new(5), IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (NodeId::new(1), SAMPLER_OUT_L),
            (NodeId::new(2), PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (NodeId::new(1), SAMPLER_OUT_R),
            (NodeId::new(3), PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (NodeId::new(2), PortId::FIRST),
            (NodeId::new(4), PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (NodeId::new(3), PortId::FIRST),
            (NodeId::new(4), PortId::FIRST),
            SignalDomain::Audio,
        )
        .connect(
            (NodeId::new(4), PortId::FIRST),
            (NodeId::new(5), PortId::FIRST),
            SignalDomain::Audio,
        )
        .tuning(
            ExecutionScope::Voice,
            PreparedTuning::equal_temperament().unwrap(),
        )
        .build()
        .expect("stereo sampler ir");

    // 2. Mono primary port graph: `PortId::FIRST` -> Output.
    let mono_ir = GraphIr::builder()
        .declaring(sampler_declarations())
        .sample(sample)
        .sample_map(SampleMap::new(vec![zone]))
        .node(
            NodeId::new(1),
            IrNodeKind::NoteSampler {
                map: SampleMapRef::new(0),
                level: perty_engine::quantities::Gain::UNITY,
                velocity_sensitivity: NormalizedValue::ZERO,
                start_offset: NormalizedValue::ZERO,
                play_mode,
                direction,
                pitch_tracking: PitchTracking::Follow,
                fine_tune: perty_engine::quantities::Cents::ZERO,
            },
            ExecutionScope::Voice,
        )
        .node(NodeId::new(5), IrNodeKind::Output, ExecutionScope::Global)
        .connect(
            (NodeId::new(1), PortId::FIRST),
            (NodeId::new(5), PortId::FIRST),
            SignalDomain::Audio,
        )
        .tuning(
            ExecutionScope::Voice,
            PreparedTuning::equal_temperament().unwrap(),
        )
        .build()
        .expect("mono sampler ir");

    let render_plan = |ir: &GraphIr| -> Vec<[f32; 2]> {
        let plan = compile(ir, &RenderConfig::new(profile))
            .into_plan()
            .expect("compile sampler plan");
        let slot = plan.resolve_note(NodeId::new(1)).unwrap();
        let ev = [PlanEvent::new(
            PlanPosition::ZERO,
            CompiledPayload::NoteOn {
                slot,
                key: MidiNote::new(note).unwrap(),
                velocity: Velocity::FULL,
            },
        )];
        let stream = AdmittedCompiledStream::admit(&plan, &ev).unwrap();
        let (mut control, mut renderer) = StreamControl::open(
            plan,
            StreamAnchor::new(SampleTime::ZERO, PlanPosition::ZERO),
        )
        .unwrap();
        let mut scheduler = CompiledEventScheduler::prepare(&mut control, &stream).unwrap();
        let mut arbiter = perty_engine::publish::PublicationArbiter::prepare(&profile).unwrap();
        let mut interleaved = vec![0.0_f32; frames * 2];
        let mut offset = 0;
        while offset < frames {
            let n = 64.min(frames - offset);
            let block = AudioBlockMut::new(
                &mut interleaved[offset * 2..(offset + n) * 2],
                n,
                ChannelLayout::Stereo,
            )
            .unwrap();
            let stats = allocation_counter::measure(|| {
                scheduler
                    .render(&mut renderer, &mut arbiter, block)
                    .unwrap();
            });
            assert_eq!(
                stats.count_total, 0,
                "sampler render must perform zero heap allocations"
            );
            offset += n;
        }
        // Drop the initial 64-frame renderer carry so index 0 aligns with PlanPosition::ZERO.
        interleaved.as_chunks::<2>().0[64..].to_vec()
    };

    let stereo = render_plan(&stereo_ir);
    let mono = render_plan(&mono_ir);
    let left: Vec<f32> = stereo.iter().map(|f| f[0]).collect();
    let right: Vec<f32> = stereo.iter().map(|f| f[1]).collect();
    let mono_out: Vec<f32> = mono.iter().map(|f| f[0]).collect();
    (mono_out, left, right)
}

#[test]
fn b4_sampler_stereo_outputs_preserve_lr_separation_and_mono_sum() {
    let rate = SampleRate::DVD_QUALITY;
    let len = 256_usize;
    let mut stereo_pcm = Vec::with_capacity(len * 2);
    let mut expected_l = Vec::with_capacity(len);
    let mut expected_r = Vec::with_capacity(len);
    for i in 0..len {
        let l = 0.2 + 0.6 * (i as f32 / len as f32);
        let r = -0.15 - 0.5 * ((i as f32 * 0.1).sin());
        stereo_pcm.push(l);
        stereo_pcm.push(r);
        expected_l.push(l);
        expected_r.push(r);
    }
    let sample = PreparedSample::prepare(stereo_pcm, ChannelLayout::Stereo, rate).unwrap();
    let region = PlaybackRegion::new(SampleFrame::FIRST, SampleFrame::new(len as u32)).unwrap();
    let zone = SampleZone::new(SampleRef::new(0), MidiNote::new(60).unwrap(), region);

    let (mono, left, right) = render_note_sampler_stereo_and_mono(
        sample,
        zone,
        SamplerPlayMode::OneShot,
        PlayDirection::Forward,
        60,
        len + 128,
    );

    for i in 0..len {
        assert!(
            (left[i] - expected_l[i]).abs() < 1e-6,
            "frame {i}: out_l must equal pure left channel (got {}, expected {})",
            left[i],
            expected_l[i]
        );
        assert!(
            (right[i] - expected_r[i]).abs() < 1e-6,
            "frame {i}: out_r must equal pure right channel (got {}, expected {})",
            right[i],
            expected_r[i]
        );
        let expected_mono = (expected_l[i] + expected_r[i]) * 0.5;
        assert!(
            (mono[i] - expected_mono).abs() < 1e-6,
            "frame {i}: primary mono out must preserve (L+R)*0.5 (got {}, expected {})",
            mono[i],
            expected_mono
        );
    }
    // Tail after OneShot ends must be silent on all three outputs.
    for i in len..len + 32 {
        assert_eq!(mono[i], 0.0);
        assert_eq!(left[i], 0.0);
        assert_eq!(right[i], 0.0);
    }

    // Mono PreparedSample must emit identical signal on out, out_l, and out_r.
    let mono_pcm: Vec<f32> = (0..len).map(|i| 0.4 * ((i as f32 * 0.07).cos())).collect();
    let mono_sample = PreparedSample::prepare(mono_pcm.clone(), ChannelLayout::Mono, rate).unwrap();
    let (m_out, m_l, m_r) = render_note_sampler_stereo_and_mono(
        mono_sample,
        zone,
        SamplerPlayMode::OneShot,
        PlayDirection::Forward,
        60,
        len + 128,
    );
    assert_eq!(m_l[..len], m_r[..len]);
    for i in 0..len {
        assert!((m_l[i] - m_out[i]).abs() < 1e-6);
        assert!((m_out[i] - mono_pcm[i]).abs() < 1e-6);
    }
}

#[test]
fn b4_sampler_loop_crossfade_eliminates_seam_discontinuity_zero_alloc() {
    let rate = SampleRate::DVD_QUALITY;
    let len = 512_usize;
    let region = PlaybackRegion::new(SampleFrame::FIRST, SampleFrame::new(len as u32)).unwrap();

    // 1. Validation: crossfade > loop_frames / 2 must be rejected by name.
    let base_loop =
        LoopRegion::new(SampleFrame::FIRST, SampleFrame::new(len as u32), region).unwrap();
    assert_eq!(
        base_loop.with_crossfade(SampleFrame::new((len / 2 + 1) as u32)),
        Err(SampleError::CrossfadeTooLong {
            crossfade: SampleFrame::new((len / 2 + 1) as u32),
            loop_frames: SampleFrame::new(len as u32),
        })
    );
    assert!(
        base_loop
            .with_crossfade(SampleFrame::new((len / 2) as u32))
            .is_ok()
    );
    assert_eq!(
        base_loop.with_crossfade(SampleFrame::FIRST).unwrap(),
        base_loop,
        "zero crossfade must match default LoopRegion::new"
    );

    // 2. Worst-case step-discontinuity stereo ramp:
    //    Left ramps -0.8 -> +0.8 (seam step = 1.60), Right ramps +0.8 -> -0.8 (seam step = 1.60).
    let mut ramp_pcm = Vec::with_capacity(len * 2);
    for i in 0..len {
        let t = i as f32 / (len - 1) as f32;
        let l = -0.8 + 1.6 * t;
        let r = 0.8 - 1.6 * t;
        ramp_pcm.push(l);
        ramp_pcm.push(r);
    }
    let sample = PreparedSample::prepare(ramp_pcm, ChannelLayout::Stereo, rate).unwrap();
    let max_step = |sig: &[f32]| -> f32 {
        sig.windows(2)
            .map(|w| (w[1] - w[0]).abs())
            .fold(0.0_f32, f32::max)
    };

    for direction in [PlayDirection::Forward, PlayDirection::Reverse] {
        for note in [60_u8, 67_u8] {
            // Control: crossfade == 0 exposes the massive ~1.60 seam click.
            let raw_zone = SampleZone::new(SampleRef::new(0), MidiNote::new(60).unwrap(), region)
                .looping(base_loop);
            let (_, raw_l, raw_r) = render_note_sampler_stereo_and_mono(
                sample.clone(),
                raw_zone,
                SamplerPlayMode::Loop,
                direction,
                note,
                2048 + 64,
            );
            assert!(
                max_step(&raw_l[1..]) > 1.4 && max_step(&raw_r[1..]) > 1.4,
                "{direction:?} note={note}: zero-crossfade control must expose the >1.4 loop seam step"
            );

            // Crossfaded: 64-frame raised-cosine crossfade eliminates the seam click cleanly.
            let cf_loop = base_loop.with_crossfade(SampleFrame::new(64)).unwrap();
            let cf_zone = SampleZone::new(SampleRef::new(0), MidiNote::new(60).unwrap(), region)
                .looping(cf_loop);
            let (cf_m, cf_l, cf_r) = render_note_sampler_stereo_and_mono(
                sample.clone(),
                cf_zone,
                SamplerPlayMode::Loop,
                direction,
                note,
                2048 + 64,
            );
            let step_l = max_step(&cf_l[1..]);
            let step_r = max_step(&cf_r[1..]);
            assert!(
                step_l < 0.15 && step_r < 0.15,
                "{direction:?} note={note}: 64-frame loop_crossfade must eliminate seam click (got max step L={step_l:.4}, R={step_r:.4})"
            );
            // Mono sum remains consistent with (L+R)*0.5 (here L == -R so mono ≈ 0.0).
            assert!(
                cf_m.iter().all(|v| v.abs() < 1e-5),
                "{direction:?} note={note}: anti-phase L/R crossfade must keep mono sum exact"
            );
        }
    }

    // 3. Unity-DC preservation: constant stereo (+0.75, -0.5) must stay completely flat
    //    (zero +3 dB equal-power bump) across repeated loop crossfade cycles.
    let mut dc_pcm = Vec::with_capacity(len * 2);
    for _ in 0..len {
        dc_pcm.push(0.75);
        dc_pcm.push(-0.5);
    }
    let dc_sample = PreparedSample::prepare(dc_pcm, ChannelLayout::Stereo, rate).unwrap();
    let cf_loop = base_loop.with_crossfade(SampleFrame::new(64)).unwrap();
    let dc_zone =
        SampleZone::new(SampleRef::new(0), MidiNote::new(60).unwrap(), region).looping(cf_loop);
    for direction in [PlayDirection::Forward, PlayDirection::Reverse] {
        let (dc_m, dc_l, dc_r) = render_note_sampler_stereo_and_mono(
            dc_sample.clone(),
            dc_zone,
            SamplerPlayMode::Loop,
            direction,
            67, // non-integer pitch ratio
            2048 + 64,
        );
        for i in 0..2048 {
            assert!(
                (dc_l[i] - 0.75).abs() < 1e-5,
                "{direction:?} frame {i}: L DC must stay flat 0.75 (got {})",
                dc_l[i]
            );
            assert!(
                (dc_r[i] + 0.5).abs() < 1e-5,
                "{direction:?} frame {i}: R DC must stay flat -0.5 (got {})",
                dc_r[i]
            );
            assert!(
                (dc_m[i] - 0.125).abs() < 1e-5,
                "{direction:?} frame {i}: mono DC must stay flat 0.125 (got {})",
                dc_m[i]
            );
        }
    }

    // 4. Sub-crop loop isolation: loud PCM outside `[loop_start, loop_end)` must NEVER leak
    //    into crossfade interpolation at fractional playback rates (both Forward and Reverse).
    let crop_len = 640_usize;
    let loop_s = 64_usize;
    let loop_e = 576_usize;
    let mut isolated_pcm = vec![0.0_f32; crop_len * 2];
    for i in 0..loop_s {
        isolated_pcm[i * 2] = 10.0;
        isolated_pcm[i * 2 + 1] = -10.0;
    }
    for i in loop_e..crop_len {
        isolated_pcm[i * 2] = 10.0;
        isolated_pcm[i * 2 + 1] = -10.0;
    }
    let iso_sample = PreparedSample::prepare(isolated_pcm, ChannelLayout::Stereo, rate).unwrap();
    let iso_region =
        PlaybackRegion::new(SampleFrame::FIRST, SampleFrame::new(crop_len as u32)).unwrap();
    let iso_loop = LoopRegion::new(
        SampleFrame::new(loop_s as u32),
        SampleFrame::new(loop_e as u32),
        iso_region,
    )
    .unwrap()
    .with_crossfade(SampleFrame::new(64))
    .unwrap();
    let iso_zone = SampleZone::new(SampleRef::new(0), MidiNote::new(60).unwrap(), iso_region)
        .looping(iso_loop);
    for direction in [PlayDirection::Forward, PlayDirection::Reverse] {
        let (iso_m, iso_l, iso_r) = render_note_sampler_stereo_and_mono(
            iso_sample.clone(),
            iso_zone,
            SamplerPlayMode::Loop,
            direction,
            67, // fractional ~1.498x speed so index == loop_end - 1 has non-zero frac
            2048 + 64,
        );
        // After the 64-frame intro (<= 50 rendered frames at 1.498x), every sample inside the
        // silent loop must remain strictly 0.0 across multiple crossfaded wraps.
        for i in 128..2048 {
            assert_eq!(
                iso_l[i], 0.0,
                "{direction:?} frame {i}: forward/reverse crossfade leaked outside loop_end on L"
            );
            assert_eq!(
                iso_r[i], 0.0,
                "{direction:?} frame {i}: forward/reverse crossfade leaked outside loop_end on R"
            );
            assert_eq!(
                iso_m[i], 0.0,
                "{direction:?} frame {i}: forward/reverse crossfade leaked outside loop_end on mono"
            );
        }
    }

    // 5. Signed-pitch reversal and zero-pitch pause inside the active crossfade window must
    //    preserve the blended phase without clicks in both Forward and Reverse modes.
    let profile = HostProfile::harness(rate, FrameCount::new(64), ChannelLayout::Stereo)
        .expect("host profile");
    let root_hz = PreparedTuning::equal_temperament()
        .unwrap()
        .frequency_of(MidiNote::new(60).unwrap())
        .as_f32();
    let cf_loop = base_loop.with_crossfade(SampleFrame::new(64)).unwrap();
    let ramp_zone =
        SampleZone::new(SampleRef::new(0), MidiNote::new(60).unwrap(), region).looping(cf_loop);
    for direction in [PlayDirection::Forward, PlayDirection::Reverse] {
        let ir = GraphIr::builder()
            .declaring(sampler_declarations())
            .sample(sample.clone())
            .sample_map(SampleMap::new(vec![ramp_zone]))
            .node(
                NodeId::new(1),
                IrNodeKind::NoteSampler {
                    map: SampleMapRef::new(0),
                    level: perty_engine::quantities::Gain::UNITY,
                    velocity_sensitivity: NormalizedValue::ZERO,
                    start_offset: NormalizedValue::ZERO,
                    play_mode: SamplerPlayMode::Loop,
                    direction,
                    pitch_tracking: PitchTracking::Follow,
                    fine_tune: perty_engine::quantities::Cents::ZERO,
                },
                ExecutionScope::Voice,
            )
            .node(NodeId::new(5), IrNodeKind::Output, ExecutionScope::Global)
            .connect(
                (NodeId::new(1), SAMPLER_OUT_L),
                (NodeId::new(5), PortId::FIRST),
                SignalDomain::Audio,
            )
            .tuning(
                ExecutionScope::Voice,
                PreparedTuning::equal_temperament().unwrap(),
            )
            .build()
            .unwrap();
        let plan = compile(&ir, &RenderConfig::new(profile))
            .into_plan()
            .unwrap();
        let note_slot = plan.resolve_note(NodeId::new(1)).unwrap();
        let pitch_slot = plan
            .resolve_parameter(NodeId::new(1), perty_engine::ir::parameters::SAMPLER_PITCH)
            .unwrap();
        // Frame 480 lands directly in the middle of the 64-frame crossfade window
        // (Forward: 448..512, Reverse: 0..64 reached after 448 steps from frame 511).
        let ev = [
            PlanEvent::new(
                PlanPosition::ZERO,
                CompiledPayload::NoteOn {
                    slot: note_slot,
                    key: MidiNote::new(60).unwrap(),
                    velocity: Velocity::FULL,
                },
            ),
            // Pause mid-crossfade for 16 frames: must hold the exact blended value.
            PlanEvent::new(
                PlanPosition::new(480),
                CompiledPayload::SetParameter {
                    slot: pitch_slot,
                    value: perty_engine::quantities::ParameterValue::ZERO,
                },
            ),
            // Reverse mid-crossfade across the entire effective loop and wrap back!
            PlanEvent::new(
                PlanPosition::new(496),
                CompiledPayload::SetParameter {
                    slot: pitch_slot,
                    value: perty_engine::quantities::ParameterValue::new(-root_hz).unwrap(),
                },
            ),
            // Pause again while reversing inside the crossfade window: must hold cleanly.
            PlanEvent::new(
                PlanPosition::new(960),
                CompiledPayload::SetParameter {
                    slot: pitch_slot,
                    value: perty_engine::quantities::ParameterValue::ZERO,
                },
            ),
        ];
        let stream = AdmittedCompiledStream::admit(&plan, &ev).unwrap();
        let (mut control, mut renderer) = StreamControl::open(
            plan,
            StreamAnchor::new(SampleTime::ZERO, PlanPosition::ZERO),
        )
        .unwrap();
        let mut scheduler = CompiledEventScheduler::prepare(&mut control, &stream).unwrap();
        let mut arbiter = perty_engine::publish::PublicationArbiter::prepare(&profile).unwrap();
        let total = 1152_usize;
        let mut interleaved = vec![0.0_f32; (total + 64) * 2];
        for chunk in interleaved.chunks_mut(128) {
            let block = AudioBlockMut::new(chunk, 64, ChannelLayout::Stereo).unwrap();
            scheduler
                .render(&mut renderer, &mut arbiter, block)
                .unwrap();
        }
        let sig: Vec<f32> = interleaved.as_chunks::<2>().0[64..]
            .iter()
            .map(|f| f[0])
            .collect();
        // Pause at 480..496 must hold exact constant blended value (zero jump at 480).
        let held_a = sig[480];
        for i in 480..496 {
            assert_eq!(
                sig[i], held_a,
                "{direction:?}: zero-pitch pause inside crossfade must hold exact blended value at frame {i}"
            );
        }
        // Pause at 960..1024 after negative-pitch reversal must also hold constant cleanly.
        let held_b = sig[960];
        for i in 960..1024 {
            assert_eq!(
                sig[i], held_b,
                "{direction:?}: zero-pitch pause after reversal must hold exact value at frame {i}"
            );
        }
        // Across the entire trajectory (including mid-fade pause, reversal, and reverse wrap),
        // there must be ZERO seam click (max single-sample step < 0.15 vs raw 1.60).
        let step = max_step(&sig[1..]);
        assert!(
            step < 0.15,
            "{direction:?}: signed-pitch reversal and pause mid-crossfade must stay click-free (max step={step:.4})"
        );
    }

    // 6. ADR-0026 offset-beyond-loop preservation when `crossfade == 0`:
    //    Crop [0, 100), loop [20, 60), forward offset 0.8 reads frame 80 then wraps to 41;
    //    reverse offset 0.1 reads frame 10 then wraps to 49.
    let linear_pcm: Vec<f32> = (0..100).map(|i| i as f32 / 100.0).collect();
    let linear_sample = PreparedSample::prepare(linear_pcm, ChannelLayout::Mono, rate).unwrap();
    let linear_region = PlaybackRegion::new(SampleFrame::FIRST, SampleFrame::new(100)).unwrap();
    let linear_loop =
        LoopRegion::new(SampleFrame::new(20), SampleFrame::new(60), linear_region).unwrap();
    let linear_zone = SampleZone::new(SampleRef::new(0), MidiNote::new(60).unwrap(), linear_region)
        .looping(linear_loop);
    for (direction, offset, expected_0, expected_1) in [
        (PlayDirection::Forward, 0.8_f32, 0.80_f32, 0.41_f32),
        (PlayDirection::Reverse, 0.1_f32, 0.10_f32, 0.49_f32),
    ] {
        let ir = GraphIr::builder()
            .declaring(sampler_declarations())
            .sample(linear_sample.clone())
            .sample_map(SampleMap::new(vec![linear_zone]))
            .node(
                NodeId::new(1),
                IrNodeKind::NoteSampler {
                    map: SampleMapRef::new(0),
                    level: perty_engine::quantities::Gain::UNITY,
                    velocity_sensitivity: NormalizedValue::ZERO,
                    start_offset: NormalizedValue::new(offset).unwrap(),
                    play_mode: SamplerPlayMode::Loop,
                    direction,
                    pitch_tracking: PitchTracking::Follow,
                    fine_tune: perty_engine::quantities::Cents::ZERO,
                },
                ExecutionScope::Voice,
            )
            .node(NodeId::new(5), IrNodeKind::Output, ExecutionScope::Global)
            .connect(
                (NodeId::new(1), PortId::FIRST),
                (NodeId::new(5), PortId::FIRST),
                SignalDomain::Audio,
            )
            .tuning(
                ExecutionScope::Voice,
                PreparedTuning::equal_temperament().unwrap(),
            )
            .build()
            .unwrap();
        let plan = compile(&ir, &RenderConfig::new(profile))
            .into_plan()
            .unwrap();
        let note_slot = plan.resolve_note(NodeId::new(1)).unwrap();
        let ev = [PlanEvent::new(
            PlanPosition::ZERO,
            CompiledPayload::NoteOn {
                slot: note_slot,
                key: MidiNote::new(60).unwrap(),
                velocity: Velocity::FULL,
            },
        )];
        let stream = AdmittedCompiledStream::admit(&plan, &ev).unwrap();
        let (mut control, mut renderer) = StreamControl::open(
            plan,
            StreamAnchor::new(SampleTime::ZERO, PlanPosition::ZERO),
        )
        .unwrap();
        let mut scheduler = CompiledEventScheduler::prepare(&mut control, &stream).unwrap();
        let mut arbiter = perty_engine::publish::PublicationArbiter::prepare(&profile).unwrap();
        let mut interleaved = vec![0.0_f32; 128 * 2];
        for chunk in interleaved.chunks_mut(128) {
            let block = AudioBlockMut::new(chunk, 64, ChannelLayout::Stereo).unwrap();
            scheduler
                .render(&mut renderer, &mut arbiter, block)
                .unwrap();
        }
        let sig: Vec<f32> = interleaved.as_chunks::<2>().0[64..]
            .iter()
            .map(|f| f[0])
            .collect();
        assert!(
            (sig[0] - expected_0).abs() < 1e-6 && (sig[1] - expected_1).abs() < 1e-6,
            "{direction:?} offset={offset}: expected ({expected_0}, {expected_1}), got ({}, {})",
            sig[0],
            sig[1]
        );
    }

    // 7. Signed-pitch reversal inside the initial excluded head/tail (`[0, 64)` in Forward,
    //    `[448, 512)` in Reverse) must crossfade smoothly into the effective loop ring.
    for direction in [PlayDirection::Forward, PlayDirection::Reverse] {
        let ir = GraphIr::builder()
            .declaring(sampler_declarations())
            .sample(sample.clone())
            .sample_map(SampleMap::new(vec![ramp_zone]))
            .node(
                NodeId::new(1),
                IrNodeKind::NoteSampler {
                    map: SampleMapRef::new(0),
                    level: perty_engine::quantities::Gain::UNITY,
                    velocity_sensitivity: NormalizedValue::ZERO,
                    start_offset: NormalizedValue::ZERO,
                    play_mode: SamplerPlayMode::Loop,
                    direction,
                    pitch_tracking: PitchTracking::Follow,
                    fine_tune: perty_engine::quantities::Cents::ZERO,
                },
                ExecutionScope::Voice,
            )
            .node(NodeId::new(5), IrNodeKind::Output, ExecutionScope::Global)
            .connect(
                (NodeId::new(1), SAMPLER_OUT_L),
                (NodeId::new(5), PortId::FIRST),
                SignalDomain::Audio,
            )
            .tuning(
                ExecutionScope::Voice,
                PreparedTuning::equal_temperament().unwrap(),
            )
            .build()
            .unwrap();
        let plan = compile(&ir, &RenderConfig::new(profile))
            .into_plan()
            .unwrap();
        let note_slot = plan.resolve_note(NodeId::new(1)).unwrap();
        let pitch_slot = plan
            .resolve_parameter(NodeId::new(1), perty_engine::ir::parameters::SAMPLER_PITCH)
            .unwrap();
        // Frame 32 sits right in the middle of the excluded head (Forward: pos=32) or
        // excluded tail (Reverse: pos=479). Reverse, pause mid-fade at 48, then continue
        // across the loop wrap and around the entire effective loop!
        let ev = [
            PlanEvent::new(
                PlanPosition::ZERO,
                CompiledPayload::NoteOn {
                    slot: note_slot,
                    key: MidiNote::new(60).unwrap(),
                    velocity: Velocity::FULL,
                },
            ),
            PlanEvent::new(
                PlanPosition::new(32),
                CompiledPayload::SetParameter {
                    slot: pitch_slot,
                    value: perty_engine::quantities::ParameterValue::new(-root_hz).unwrap(),
                },
            ),
            PlanEvent::new(
                PlanPosition::new(48),
                CompiledPayload::SetParameter {
                    slot: pitch_slot,
                    value: perty_engine::quantities::ParameterValue::ZERO,
                },
            ),
            PlanEvent::new(
                PlanPosition::new(64),
                CompiledPayload::SetParameter {
                    slot: pitch_slot,
                    value: perty_engine::quantities::ParameterValue::new(-root_hz).unwrap(),
                },
            ),
        ];
        let stream = AdmittedCompiledStream::admit(&plan, &ev).unwrap();
        let (mut control, mut renderer) = StreamControl::open(
            plan,
            StreamAnchor::new(SampleTime::ZERO, PlanPosition::ZERO),
        )
        .unwrap();
        let mut scheduler = CompiledEventScheduler::prepare(&mut control, &stream).unwrap();
        let mut arbiter = perty_engine::publish::PublicationArbiter::prepare(&profile).unwrap();
        let total = 768_usize;
        let mut interleaved = vec![0.0_f32; (total + 64) * 2];
        for chunk in interleaved.chunks_mut(128) {
            let block = AudioBlockMut::new(chunk, 64, ChannelLayout::Stereo).unwrap();
            scheduler
                .render(&mut renderer, &mut arbiter, block)
                .unwrap();
        }
        let sig: Vec<f32> = interleaved.as_chunks::<2>().0[64..]
            .iter()
            .map(|f| f[0])
            .collect();
        let held = sig[48];
        for i in 48..64 {
            assert_eq!(
                sig[i], held,
                "{direction:?}: pause during intro-reversal fade must hold exact value at frame {i}"
            );
        }
        let step = max_step(&sig[1..]);
        assert!(
            step < 0.20,
            "{direction:?}: reversing inside excluded head/tail must wrap smoothly without clicks (max step={step:.4})"
        );
    }

    // 8. Negative pitch already active at trigger (frame 0 at `loop_start` in Forward, or
    //    `loop_end - 1` in Reverse) enters the C1 crossfade ring cleanly without a seam click.
    for direction in [PlayDirection::Forward, PlayDirection::Reverse] {
        let ir = GraphIr::builder()
            .declaring(sampler_declarations())
            .sample(sample.clone())
            .sample_map(SampleMap::new(vec![ramp_zone]))
            .node(
                NodeId::new(1),
                IrNodeKind::NoteSampler {
                    map: SampleMapRef::new(0),
                    level: perty_engine::quantities::Gain::UNITY,
                    velocity_sensitivity: NormalizedValue::ZERO,
                    start_offset: NormalizedValue::ZERO,
                    play_mode: SamplerPlayMode::Loop,
                    direction,
                    pitch_tracking: PitchTracking::Follow,
                    fine_tune: perty_engine::quantities::Cents::ZERO,
                },
                ExecutionScope::Voice,
            )
            .node(NodeId::new(5), IrNodeKind::Output, ExecutionScope::Global)
            .connect(
                (NodeId::new(1), SAMPLER_OUT_L),
                (NodeId::new(5), PortId::FIRST),
                SignalDomain::Audio,
            )
            .tuning(
                ExecutionScope::Voice,
                PreparedTuning::equal_temperament().unwrap(),
            )
            .build()
            .unwrap();
        let plan = compile(&ir, &RenderConfig::new(profile))
            .into_plan()
            .unwrap();
        let note_slot = plan.resolve_note(NodeId::new(1)).unwrap();
        let pitch_slot = plan
            .resolve_parameter(NodeId::new(1), perty_engine::ir::parameters::SAMPLER_PITCH)
            .unwrap();
        let ev = [
            PlanEvent::new(
                PlanPosition::ZERO,
                CompiledPayload::NoteOn {
                    slot: note_slot,
                    key: MidiNote::new(60).unwrap(),
                    velocity: Velocity::FULL,
                },
            ),
            PlanEvent::new(
                PlanPosition::ZERO,
                CompiledPayload::SetParameter {
                    slot: pitch_slot,
                    value: perty_engine::quantities::ParameterValue::new(-root_hz).unwrap(),
                },
            ),
        ];
        let stream = AdmittedCompiledStream::admit(&plan, &ev).unwrap();
        let (mut control, mut renderer) = StreamControl::open(
            plan,
            StreamAnchor::new(SampleTime::ZERO, PlanPosition::ZERO),
        )
        .unwrap();
        let mut scheduler = CompiledEventScheduler::prepare(&mut control, &stream).unwrap();
        let mut arbiter = perty_engine::publish::PublicationArbiter::prepare(&profile).unwrap();
        let total = 768_usize;
        let mut interleaved = vec![0.0_f32; (total + 64) * 2];
        for chunk in interleaved.chunks_mut(128) {
            let block = AudioBlockMut::new(chunk, 64, ChannelLayout::Stereo).unwrap();
            scheduler
                .render(&mut renderer, &mut arbiter, block)
                .unwrap();
        }
        let sig: Vec<f32> = interleaved.as_chunks::<2>().0[64..]
            .iter()
            .map(|f| f[0])
            .collect();
        let step = max_step(&sig[1..]);
        assert!(
            step < 0.15,
            "{direction:?}: negative pitch at trigger must stay click-free (max step={step:.4})"
        );
    }

    // 8b. Fractional intro reversal (0.25x speed reversing after 1 frame at pos=0.25) AND
    //     initial pause at boundary followed by reversal must both stay completely click-free!
    for direction in [PlayDirection::Forward, PlayDirection::Reverse] {
        for (case_name, pitch_0, pitch_1) in [
            ("0.25x fractional reversal", root_hz * 0.25, -root_hz * 0.25),
            ("pause-at-start then reverse", 0.0_f32, -root_hz),
        ] {
            let ir = GraphIr::builder()
                .declaring(sampler_declarations())
                .sample(sample.clone())
                .sample_map(SampleMap::new(vec![ramp_zone]))
                .node(
                    NodeId::new(1),
                    IrNodeKind::NoteSampler {
                        map: SampleMapRef::new(0),
                        level: perty_engine::quantities::Gain::UNITY,
                        velocity_sensitivity: NormalizedValue::ZERO,
                        start_offset: NormalizedValue::ZERO,
                        play_mode: SamplerPlayMode::Loop,
                        direction,
                        pitch_tracking: PitchTracking::Follow,
                        fine_tune: perty_engine::quantities::Cents::ZERO,
                    },
                    ExecutionScope::Voice,
                )
                .node(NodeId::new(5), IrNodeKind::Output, ExecutionScope::Global)
                .connect(
                    (NodeId::new(1), SAMPLER_OUT_L),
                    (NodeId::new(5), PortId::FIRST),
                    SignalDomain::Audio,
                )
                .tuning(
                    ExecutionScope::Voice,
                    PreparedTuning::equal_temperament().unwrap(),
                )
                .build()
                .unwrap();
            let plan = compile(&ir, &RenderConfig::new(profile))
                .into_plan()
                .unwrap();
            let note_slot = plan.resolve_note(NodeId::new(1)).unwrap();
            let pitch_slot = plan
                .resolve_parameter(NodeId::new(1), perty_engine::ir::parameters::SAMPLER_PITCH)
                .unwrap();
            let ev = [
                PlanEvent::new(
                    PlanPosition::ZERO,
                    CompiledPayload::NoteOn {
                        slot: note_slot,
                        key: MidiNote::new(60).unwrap(),
                        velocity: Velocity::FULL,
                    },
                ),
                PlanEvent::new(
                    PlanPosition::ZERO,
                    CompiledPayload::SetParameter {
                        slot: pitch_slot,
                        value: perty_engine::quantities::ParameterValue::new(pitch_0).unwrap(),
                    },
                ),
                PlanEvent::new(
                    PlanPosition::new(1),
                    CompiledPayload::SetParameter {
                        slot: pitch_slot,
                        value: perty_engine::quantities::ParameterValue::new(pitch_1).unwrap(),
                    },
                ),
                // Mid-seam pause must hold exact value with zero step.
                PlanEvent::new(
                    PlanPosition::new(32),
                    CompiledPayload::SetParameter {
                        slot: pitch_slot,
                        value: perty_engine::quantities::ParameterValue::ZERO,
                    },
                ),
                PlanEvent::new(
                    PlanPosition::new(48),
                    CompiledPayload::SetParameter {
                        slot: pitch_slot,
                        value: perty_engine::quantities::ParameterValue::new(pitch_1).unwrap(),
                    },
                ),
            ];
            let stream = AdmittedCompiledStream::admit(&plan, &ev).unwrap();
            let (mut control, mut renderer) = StreamControl::open(
                plan,
                StreamAnchor::new(SampleTime::ZERO, PlanPosition::ZERO),
            )
            .unwrap();
            let mut scheduler = CompiledEventScheduler::prepare(&mut control, &stream).unwrap();
            let mut arbiter = perty_engine::publish::PublicationArbiter::prepare(&profile).unwrap();
            let total = 768_usize;
            let mut interleaved = vec![0.0_f32; (total + 64) * 2];
            for chunk in interleaved.chunks_mut(128) {
                let block = AudioBlockMut::new(chunk, 64, ChannelLayout::Stereo).unwrap();
                scheduler
                    .render(&mut renderer, &mut arbiter, block)
                    .unwrap();
            }
            let sig: Vec<f32> = interleaved.as_chunks::<2>().0[64..]
                .iter()
                .map(|f| f[0])
                .collect();
            let held = sig[32];
            for i in 32..48 {
                assert_eq!(
                    sig[i], held,
                    "{direction:?} ({case_name}): pause during seam fade must hold exact value at frame {i}"
                );
            }
            let step = max_step(&sig[1..]);
            assert!(
                step < 0.15,
                "{direction:?} ({case_name}): fractional/paused reversal near loop wall must stay click-free (max step={step:.4})"
            );
        }
    }

    // 9. Reverse intro starting at a fractional position in the last loop frame (`575.5`
    //    inside `[64, 576)` of `0..640` with loud `±10.0` PCM at frame 576) must stay strictly
    //    silent (`0.0`) from frame 0 without reading frame 576.
    {
        let frac_offset = 575.5_f32 / crop_len as f32;
        let ir = GraphIr::builder()
            .declaring(sampler_declarations())
            .sample(iso_sample.clone())
            .sample_map(SampleMap::new(vec![iso_zone]))
            .node(
                NodeId::new(1),
                IrNodeKind::NoteSampler {
                    map: SampleMapRef::new(0),
                    level: perty_engine::quantities::Gain::UNITY,
                    velocity_sensitivity: NormalizedValue::ZERO,
                    start_offset: NormalizedValue::new(frac_offset).unwrap(),
                    play_mode: SamplerPlayMode::Loop,
                    direction: PlayDirection::Reverse,
                    pitch_tracking: PitchTracking::Follow,
                    fine_tune: perty_engine::quantities::Cents::ZERO,
                },
                ExecutionScope::Voice,
            )
            .node(NodeId::new(5), IrNodeKind::Output, ExecutionScope::Global)
            .connect(
                (NodeId::new(1), SAMPLER_OUT_L),
                (NodeId::new(5), PortId::FIRST),
                SignalDomain::Audio,
            )
            .tuning(
                ExecutionScope::Voice,
                PreparedTuning::equal_temperament().unwrap(),
            )
            .build()
            .unwrap();
        let plan = compile(&ir, &RenderConfig::new(profile))
            .into_plan()
            .unwrap();
        let note_slot = plan.resolve_note(NodeId::new(1)).unwrap();
        let ev = [PlanEvent::new(
            PlanPosition::ZERO,
            CompiledPayload::NoteOn {
                slot: note_slot,
                key: MidiNote::new(60).unwrap(),
                velocity: Velocity::FULL,
            },
        )];
        let stream = AdmittedCompiledStream::admit(&plan, &ev).unwrap();
        let (mut control, mut renderer) = StreamControl::open(
            plan,
            StreamAnchor::new(SampleTime::ZERO, PlanPosition::ZERO),
        )
        .unwrap();
        let mut scheduler = CompiledEventScheduler::prepare(&mut control, &stream).unwrap();
        let mut arbiter = perty_engine::publish::PublicationArbiter::prepare(&profile).unwrap();
        let mut interleaved = vec![0.0_f32; 256 * 2];
        for chunk in interleaved.chunks_mut(128) {
            let block = AudioBlockMut::new(chunk, 64, ChannelLayout::Stereo).unwrap();
            scheduler
                .render(&mut renderer, &mut arbiter, block)
                .unwrap();
        }
        let sig: Vec<f32> = interleaved.as_chunks::<2>().0[64..]
            .iter()
            .map(|f| f[0])
            .collect();
        for (i, &v) in sig.iter().enumerate() {
            assert_eq!(
                v, 0.0,
                "reverse intro at fractional last loop frame 575.5 leaked outside loop at frame {i}"
            );
        }
    }

    // 10. Signed-pitch entry into the fade window from outside the loop bounds must stay
    //     click-free for both directions: Forward entering `[loop_end - cf, loop_end)` from
    //     `>= loop_end` under negative pitch, and Reverse entering `[loop_start, loop_start + cf)`
    //     from `< loop_start` under negative pitch.
    {
        let ramp_len = 640_usize;
        let mut ramp_frames = Vec::with_capacity(ramp_len);
        for i in 0..ramp_len {
            ramp_frames.push(-0.8 + 1.6 * (i as f32 / (ramp_len - 1) as f32));
        }
        let ramp_sample = PreparedSample::prepare(ramp_frames, ChannelLayout::Mono, rate).unwrap();
        let ramp_region =
            PlaybackRegion::new(SampleFrame::FIRST, SampleFrame::new(ramp_len as u32)).unwrap();
        let ramp_loop = LoopRegion::new(SampleFrame::new(64), SampleFrame::new(576), ramp_region)
            .unwrap()
            .with_crossfade(SampleFrame::new(64))
            .unwrap();
        let ramp_zone = SampleZone::new(SampleRef::new(0), MidiNote::new(60).unwrap(), ramp_region)
            .looping(ramp_loop);
        for (direction, start_frame, pitch_val, label) in [
            (
                PlayDirection::Forward,
                600.0_f32,
                -1.0_f32,
                "forward-outside-tail-neg1",
            ),
            (
                PlayDirection::Forward,
                580.0_f32,
                -0.25_f32,
                "forward-outside-tail-neg025",
            ),
            (
                PlayDirection::Reverse,
                40.0_f32,
                -1.0_f32,
                "reverse-outside-head-neg1",
            ),
            (
                PlayDirection::Reverse,
                60.0_f32,
                -0.25_f32,
                "reverse-outside-head-neg025",
            ),
        ] {
            let ir = GraphIr::builder()
                .declaring(sampler_declarations())
                .sample(ramp_sample.clone())
                .sample_map(SampleMap::new(vec![ramp_zone]))
                .node(
                    NodeId::new(1),
                    IrNodeKind::NoteSampler {
                        map: SampleMapRef::new(0),
                        level: perty_engine::quantities::Gain::UNITY,
                        velocity_sensitivity: NormalizedValue::ZERO,
                        start_offset: NormalizedValue::new(start_frame / ramp_len as f32).unwrap(),
                        play_mode: SamplerPlayMode::Loop,
                        direction,
                        pitch_tracking: PitchTracking::Follow,
                        fine_tune: perty_engine::quantities::Cents::ZERO,
                    },
                    ExecutionScope::Voice,
                )
                .node(NodeId::new(5), IrNodeKind::Output, ExecutionScope::Global)
                .connect(
                    (NodeId::new(1), SAMPLER_OUT_L),
                    (NodeId::new(5), PortId::FIRST),
                    SignalDomain::Audio,
                )
                .tuning(
                    ExecutionScope::Voice,
                    PreparedTuning::equal_temperament().unwrap(),
                )
                .build()
                .unwrap();
            let plan = compile(&ir, &RenderConfig::new(profile))
                .into_plan()
                .unwrap();
            let note_slot = plan.resolve_note(NodeId::new(1)).unwrap();
            let pitch_slot = plan
                .resolve_parameter(NodeId::new(1), perty_engine::ir::parameters::SAMPLER_PITCH)
                .unwrap();
            let ev = [
                PlanEvent::new(
                    PlanPosition::ZERO,
                    CompiledPayload::NoteOn {
                        slot: note_slot,
                        key: MidiNote::new(60).unwrap(),
                        velocity: Velocity::FULL,
                    },
                ),
                PlanEvent::new(
                    PlanPosition::ZERO,
                    CompiledPayload::SetParameter {
                        slot: pitch_slot,
                        value: perty_engine::quantities::ParameterValue::new(pitch_val * root_hz)
                            .unwrap(),
                    },
                ),
            ];
            let stream = AdmittedCompiledStream::admit(&plan, &ev).unwrap();
            let (mut control, mut renderer) = StreamControl::open(
                plan,
                StreamAnchor::new(SampleTime::ZERO, PlanPosition::ZERO),
            )
            .unwrap();
            let mut scheduler = CompiledEventScheduler::prepare(&mut control, &stream).unwrap();
            let mut arbiter = perty_engine::publish::PublicationArbiter::prepare(&profile).unwrap();
            let total = 2304_usize;
            let mut interleaved = vec![0.0_f32; (total + 64) * 2];
            for chunk in interleaved.chunks_mut(128) {
                let block = AudioBlockMut::new(chunk, 64, ChannelLayout::Stereo).unwrap();
                scheduler
                    .render(&mut renderer, &mut arbiter, block)
                    .unwrap();
            }
            let sig: Vec<f32> = interleaved.as_chunks::<2>().0[64..]
                .iter()
                .map(|f| f[0])
                .collect();
            // Non-vacuity: confirm playback actually started outside the loop and crossed
            // through the fade window to reach the opposite end of the ramp inside the loop.
            match direction {
                PlayDirection::Forward => {
                    assert!(
                        sig[0] > 0.6 && sig.iter().any(|&v| v < -0.4),
                        "{label}: must start in positive post-loop tail (sig[0]={:.4}) and cross into negative loop body",
                        sig[0]
                    );
                }
                PlayDirection::Reverse => {
                    assert!(
                        sig[0] < -0.6 && sig.iter().any(|&v| v > 0.4),
                        "{label}: must start in negative pre-loop head (sig[0]={:.4}) and cross into positive loop body",
                        sig[0]
                    );
                }
                PlayDirection::PingPong => unreachable!(),
            }
            let step = max_step(&sig[1..]);
            assert!(
                step < 0.08,
                "{label}: signed-pitch entry into fade window must stay click-free (max step={step:.4})"
            );
        }
    }

    // 11. Admission refuses a `LoopRegion` constructed against a wider region when attached
    //     to a narrower `SampleZone` crop (preventing out-of-crop partner reads).
    let narrower_crop = PlaybackRegion::new(SampleFrame::new(128), SampleFrame::new(512)).unwrap();
    let mismatched_zone =
        SampleZone::new(SampleRef::new(0), MidiNote::new(60).unwrap(), narrower_crop)
            .looping(cf_loop); // `cf_loop` is `0..512`, outside `128..512`
    let mismatched_err = GraphIr::builder()
        .sample(sample)
        .sample_map(SampleMap::new(vec![mismatched_zone]))
        .node(NodeId::new(5), IrNodeKind::Output, ExecutionScope::Global)
        .build()
        .expect_err("LoopRegion outside its zone's actual PlaybackRegion must be rejected");
    assert!(
        matches!(
            mismatched_err,
            perty_engine::ir::IrError::LoopOutsideRegion {
                zone: 0,
                start,
                end,
                region_start,
                region_end,
                ..
            } if start == SampleFrame::FIRST
                && end == SampleFrame::new(512)
                && region_start == SampleFrame::new(128)
                && region_end == SampleFrame::new(512)
        ),
        "expected IrError::LoopOutsideRegion, got {mismatched_err:?}"
    );
}
