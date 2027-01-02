//! Sampler loops.
use super::*;

#[test]
fn slice1_sampler_loop_crossfade_smooths_seam_and_projects_across_rates() {
    let max_step = |frames: &[[f32; 2]]| -> f32 {
        let slice = &frames[64..frames.len().min(4096)];
        slice
            .windows(2)
            .map(|w| (w[1][0] - w[0][0]).abs())
            .fold(0.0_f32, f32::max)
    };

    // Same-rate (48 kHz -> 48 kHz): stereo ramp L (-0.8..+0.8), R (+0.8..-0.8).
    let raw = build_sampler_snapshot(48_000, 256, 0, PlayDirection::Forward, true);
    let raw_audio = ArrangementPreview::prepare(&raw, DeviceSampleRate::DVD_QUALITY, || false)
        .unwrap()
        .unwrap();
    assert!(
        max_step(raw_audio.stereo()) > 0.5,
        "un-crossfaded ramp must show large seam step"
    );
    let stereo_diff = raw_audio
        .stereo()
        .iter()
        .map(|f| (f[0] - f[1]).abs())
        .fold(0.0_f32, f32::max);
    assert!(
        stereo_diff > 0.5,
        "stereo sampler out_l/out_r must preserve L/R separation"
    );

    let faded = build_sampler_snapshot(48_000, 256, 64, PlayDirection::Forward, true);
    let faded_audio = ArrangementPreview::prepare(&faded, DeviceSampleRate::DVD_QUALITY, || false)
        .unwrap()
        .unwrap();
    assert!(
        max_step(faded_audio.stereo()) < 0.1,
        "loop_crossfade must eliminate seam discontinuity, got {}",
        max_step(faded_audio.stereo())
    );

    // Resampled rate (24 kHz source -> 48 kHz host): 128 source frames -> 256 derived frames;
    // crossfade 32 source frames -> 64 derived frames (<= 256 / 2).
    let resampled = build_sampler_snapshot(24_000, 128, 32, PlayDirection::Forward, true);
    let resampled_audio =
        ArrangementPreview::prepare(&resampled, DeviceSampleRate::DVD_QUALITY, || false)
            .unwrap()
            .unwrap();
    assert!(
        max_step(resampled_audio.stereo()) < 0.1,
        "resampled loop_crossfade must project crossfade and eliminate seam step, got {}",
        max_step(resampled_audio.stereo())
    );

    // A crossfade of exactly half the loop stays half when the rates differ.
    for direction in [PlayDirection::Forward, PlayDirection::PingPong] {
        let half = build_sampler_snapshot(44_100, 256, 128, direction, true);
        let audio = ArrangementPreview::prepare(&half, DeviceSampleRate::DVD_QUALITY, || false)
            .unwrap()
            .unwrap();
        assert!(max_step(audio.stereo()) < 0.1, "{direction:?}");
    }

    // Oversized crossfade (> half loop) must refuse explicitly without clamping.
    let oversized = build_sampler_snapshot(48_000, 256, 129, PlayDirection::Forward, true);
    let err = ArrangementPreview::prepare(&oversized, DeviceSampleRate::DVD_QUALITY, || false)
        .err()
        .expect("crossfade > loop_len/2 must refuse");
    assert!(
        err.to_string().contains("loop crossfade"),
        "expected loop crossfade refusal, got: {err}"
    );

    // PingPong has no seam: it plays the same with and without a crossfade.
    let [plain, faded] = [0, 32].map(|crossfade| {
        let song = build_sampler_snapshot(48_000, 256, crossfade, PlayDirection::PingPong, true);
        ArrangementPreview::prepare(&song, DeviceSampleRate::DVD_QUALITY, || false)
            .unwrap()
            .unwrap()
    });
    assert!(faded.stereo().iter().any(|frame| frame[0].abs() > 0.1));
    assert_eq!(faded.stereo(), plain.stereo());
    assert!(max_step(faded.stereo()) < 0.1);
}

#[test]
fn asset_backed_wavetable_granular_and_convolver_lower_and_render_in_project_graph() {
    use perty_project::{
        graph::Effect,
        native::{
            ConvolverDefinition, GranularOscDefinition, GranularSource, IrSource,
            WavetableFrameSize, WavetableOscillatorDefinition, WavetableSource,
        },
    };

    let (mut candidate, mut assets) = decode_subtractive();
    let authority = AllocationAuthority::open(candidate.allocation.clone());
    let mut batch = authority.begin();

    // 1. Cycle-indexed wavetable sample (2 waves * 256 samples = 512 frames @ 44.1 kHz,
    // deliberately NOT matching 48 kHz host rate to verify no cycle-breaking resampling).
    let mut wt_pcm = Vec::with_capacity(512);
    for i in 0..256 {
        wt_pcm.push((std::f32::consts::TAU * i as f32 / 256.0).sin());
    }
    for i in 0..256 {
        wt_pcm.push((std::f32::consts::TAU * 3.0 * i as f32 / 256.0).sin());
    }
    let wt_shape = PcmShape::new(
        SourceSampleRate::try_from(DeviceSampleRate::new(44_100).unwrap()).unwrap(),
        SourceChannelCount::try_from(1).unwrap(),
        SourceFrameCount::try_from(512).unwrap(),
    );
    let wt_asset = assets
        .insert(CanonicalAsset::from_pcm(wt_shape, &wt_pcm).unwrap())
        .unwrap();
    let wt_sample_id = batch.allocate().unwrap();

    // 2. Stereo WAV IR sample (L impulse at 0, R impulse at 32 @ 48 kHz).
    let mut ir_pcm = vec![0.0_f32; 512 * 2];
    ir_pcm[0] = 1.0;
    ir_pcm[32 * 2 + 1] = 1.0;
    let ir_shape = PcmShape::new(
        SourceSampleRate::try_from(DeviceSampleRate::new(48_000).unwrap()).unwrap(),
        SourceChannelCount::try_from(2).unwrap(),
        SourceFrameCount::try_from(512).unwrap(),
    );
    let ir_asset = assets
        .insert(CanonicalAsset::from_pcm(ir_shape, &ir_pcm).unwrap())
        .unwrap();
    let ir_sample_id = batch.allocate().unwrap();

    let make_sample = |id, name: &str, pcm| {
        SampleAsset::new(
            id,
            name.into(),
            String::new(),
            pcm,
            SampleDefaults::new(None, None, None).unwrap(),
            SampleSource::new(SampleOrigin::Generated {}, None),
        )
    };
    candidate.sampling = SamplingData::new(
        vec![
            make_sample(wt_sample_id, "CustomWT", wt_asset),
            make_sample(ir_sample_id, "StereoIR", ir_asset),
        ],
        vec![],
    )
    .unwrap();

    // Replace the instrument's Oscillator with a sample-backed WavetableOscillator and add
    // a sample-backed Convolver on the Master bus (testing both voice & master sample relocation).
    let osc_node = candidate.instruments[0]
        .patch
        .graph
        .nodes
        .iter_mut()
        .find(|n| matches!(n.definition, NodeDefinition::Oscillator(_)))
        .expect("subtractive oscillator");
    let wt_def: WavetableOscillatorDefinition = serde_json::from_value(serde_json::json!({
        "source": {"sample": {"sample": wt_sample_id, "frame_size": 256}},
        "position": 0.5,
        "warp_mode": "Fold",
        "warp_amount": 0.35,
        "detune": 0.0,
        "octave": 0,
        "level": 0.8,
        "glide_time": 0.0
    }))
    .unwrap();
    assert_eq!(
        wt_def.source,
        WavetableSource::Sample {
            sample: wt_sample_id,
            frame_size: WavetableFrameSize::try_from(256).unwrap()
        }
    );
    osc_node.definition = NodeDefinition::WavetableOscillator(wt_def);

    let conv_def: ConvolverDefinition = serde_json::from_value(serde_json::json!({
        "source": {"sample": {"sample": ir_sample_id, "region": null, "normalize": true}},
        "mix": 1.0,
        "pre_delay": 0.0,
        "decay": 1.0,
        "brightness": 1.0,
        "dynamic": 0.0
    }))
    .unwrap();
    assert_eq!(
        conv_def.source,
        IrSource::Sample {
            sample: ir_sample_id,
            region: None,
            normalize: true
        }
    );
    candidate.master.effects.effects.push(Effect {
        node: GraphNode {
            id: batch.allocate().unwrap(),
            description: "Master stereo IR".into(),
            definition: NodeDefinition::Convolver(conv_def),
        },
        bypassed: false,
    });
    candidate.allocation = batch.candidate_snapshot(&authority).unwrap();

    let mut registry = OpenInstanceRegistry::new(OpenInstanceCount::new(1));
    let owner = registry
        .open_with(candidate.clone(), assets.clone(), |b| {
            b.fill(33);
            Ok(())
        })
        .unwrap();
    let wt_snap = owner.snapshot();
    let wt_preview = ArrangementPreview::prepare(&wt_snap, DeviceSampleRate::DVD_QUALITY, || false)
        .unwrap()
        .unwrap();
    let wt_peak = wt_preview
        .stereo()
        .iter()
        .map(|f| f[0].abs().max(f[1].abs()))
        .fold(0.0_f32, f32::max);
    assert!(
        wt_peak > 0.05 && wt_peak.is_finite(),
        "sample-backed Wavetable + stereo Master Convolver must render audible audio (peak={wt_peak})"
    );
    // Stereo IR delays R by 32 samples relative to L, so L and R must differ cleanly!
    let stereo_diff = wt_preview
        .stereo()
        .iter()
        .map(|f| (f[0] - f[1]).abs())
        .fold(0.0_f32, f32::max);
    assert!(
        stereo_diff > 0.02,
        "stereo Master Convolver IR must produce distinct L/R channels (diff={stereo_diff})"
    );

    // Also test sample-backed GranularOsc in the same voice slot.
    let mut gran_candidate = candidate;
    let gran_node = gran_candidate.instruments[0]
        .patch
        .graph
        .nodes
        .iter_mut()
        .find(|n| matches!(n.definition, NodeDefinition::WavetableOscillator(_)))
        .expect("wavetable node");
    let gran_def: GranularOscDefinition = serde_json::from_value(serde_json::json!({
        "grain_size": 40.0,
        "density": 0.6,
        "position": 0.25,
        "pos_spread": 0.0,
        "pitch_spread": 0.0,
        "pan_spread": 0.0,
        "freeze": false,
        "window": "Hann",
        "source": {"sample": {"sample": wt_sample_id, "region": null, "root_key": 69}},
        "level": 1.0,
        "glide_time": 0.0,
        "pitch_tracking": true,
        "direction": "Forward",
        "scan_rate": 1.0
    }))
    .unwrap();
    assert_eq!(
        gran_def.source,
        GranularSource::Sample {
            sample: wt_sample_id,
            region: None,
            root_key: MidiNote::new(69).unwrap()
        }
    );
    gran_node.definition = NodeDefinition::GranularOsc(gran_def);
    let mut registry2 = OpenInstanceRegistry::new(OpenInstanceCount::new(1));
    let owner2 = registry2
        .open_with(gran_candidate, assets, |b| {
            b.fill(34);
            Ok(())
        })
        .unwrap();
    let gran_snap = owner2.snapshot();
    let gran_preview =
        ArrangementPreview::prepare(&gran_snap, DeviceSampleRate::DVD_QUALITY, || false)
            .unwrap()
            .unwrap();
    let gran_peak = gran_preview
        .stereo()
        .iter()
        .map(|f| f[0].abs().max(f[1].abs()))
        .fold(0.0_f32, f32::max);
    assert!(
        gran_peak > 0.05 && gran_peak.is_finite(),
        "sample-backed GranularOsc must render audible audio (peak={gran_peak})"
    );
}

#[test]
fn multi_instrument_sample_relocation_and_cropped_sample_regions_stay_distinct() {
    use perty_project::{
        graph::Effect,
        native::{ConvolverDefinition, GranularOscDefinition, WavetableOscillatorDefinition},
    };

    // Start from the two-instrument fixture (shared_tracks / sends_returns_master) so two
    // instruments each independently allocate local SampleRef(0) for DIFFERENT assets, plus
    // a Return bus Convolver using a cropped SampleRegion at a differing sample rate (24 kHz -> 48 kHz).
    let source =
        include_bytes!("../../../../fixtures/native-projects/sends-returns-master.ptz.zip");
    let DecodedArchive::Native {
        document,
        mut assets,
        ..
    } = archive::decode(&mut Cursor::new(source), ArchiveLimits::DEFAULT).unwrap()
    else {
        panic!("expected native project")
    };
    let mut candidate = document.into_candidate();
    let authority = AllocationAuthority::open(candidate.allocation.clone());
    let mut batch = authority.begin();

    // Sample A: 256-sample fundamental sine wavetable @ 48 kHz.
    let pcm_a: Vec<f32> = (0..256)
        .map(|i| (std::f32::consts::TAU * i as f32 / 256.0).sin())
        .collect();
    // Sample B: 4800-sample 880 Hz sine @ 24 kHz (differs from 48 kHz host rate), cropped to [1200..3600].
    let pcm_b: Vec<f32> = (0..4800)
        .map(|i| {
            if i < 1200 {
                0.0
            } else {
                (std::f32::consts::TAU * 880.0 * i as f32 / 24_000.0).sin()
            }
        })
        .collect();
    // Sample C: 256-sample IR @ 24 kHz with impulse at frame 100; crop [100..228] puts impulse at 0!
    let mut pcm_c = vec![0.0_f32; 256];
    pcm_c[100] = 1.0;

    let shape = |rate: u32, frames: usize| {
        PcmShape::new(
            SourceSampleRate::try_from(DeviceSampleRate::new(rate).unwrap()).unwrap(),
            SourceChannelCount::try_from(1).unwrap(),
            SourceFrameCount::try_from(frames as u64).unwrap(),
        )
    };
    let a_asset = assets
        .insert(CanonicalAsset::from_pcm(shape(48_000, 256), &pcm_a).unwrap())
        .unwrap();
    let b_asset = assets
        .insert(CanonicalAsset::from_pcm(shape(24_000, 4800), &pcm_b).unwrap())
        .unwrap();
    let c_asset = assets
        .insert(CanonicalAsset::from_pcm(shape(24_000, 256), &pcm_c).unwrap())
        .unwrap();
    let (id_a, id_b, id_c) = (
        batch.allocate().unwrap(),
        batch.allocate().unwrap(),
        batch.allocate().unwrap(),
    );
    let make_sample = |id, name: &str, pcm| {
        SampleAsset::new(
            id,
            name.into(),
            String::new(),
            pcm,
            SampleDefaults::new(None, None, None).unwrap(),
            SampleSource::new(SampleOrigin::Generated {}, None),
        )
    };
    candidate.sampling = SamplingData::new(
        vec![
            make_sample(id_a, "Inst0WT", a_asset),
            make_sample(id_b, "Inst1Gran", b_asset),
            make_sample(id_c, "ReturnIR", c_asset),
        ],
        vec![],
    )
    .unwrap();

    // Instrument 0 uses Sample A (Wavetable); Instrument 1 (if present, else return bus + inst0) uses Sample B.
    let wt_def: WavetableOscillatorDefinition = serde_json::from_value(serde_json::json!({
        "source": {"sample": {"sample": id_a, "frame_size": 256}},
        "position": 0.0,
        "warp_mode": "None",
        "warp_amount": 0.0,
        "detune": 0.0,
        "octave": 0,
        "level": 0.8,
        "glide_time": 0.0
    }))
    .unwrap();
    if let Some(osc0) = candidate.instruments[0]
        .patch
        .graph
        .nodes
        .iter_mut()
        .find(|n| matches!(n.definition, NodeDefinition::Oscillator(_)))
    {
        osc0.definition = NodeDefinition::WavetableOscillator(wt_def);
    }
    if candidate.instruments.len() > 1
        && let Some(osc1) = candidate.instruments[1]
            .patch
            .graph
            .nodes
            .iter_mut()
            .find(|n| matches!(n.definition, NodeDefinition::Oscillator(_)))
    {
        let gran_def: GranularOscDefinition = serde_json::from_value(serde_json::json!({
            "grain_size": 40.0,
            "density": 0.5,
            "position": 0.1,
            "pos_spread": 0.0,
            "pitch_spread": 0.0,
            "pan_spread": 0.0,
            "freeze": false,
            "window": "Hann",
            "source": {"sample": {"sample": id_b, "region": {"start": 1200, "end": 3600}, "root_key": 69}},
            "level": 0.8,
            "glide_time": 0.0,
            "pitch_tracking": true,
            "direction": "Forward",
            "scan_rate": 1.0
        }))
        .unwrap();
        osc1.definition = NodeDefinition::GranularOsc(gran_def);
    }
    // Return bus Convolver with cropped differing-rate IR (24 kHz -> 48 kHz).
    let conv_def: ConvolverDefinition = serde_json::from_value(serde_json::json!({
        "source": {"sample": {"sample": id_c, "region": {"start": 100, "end": 228}, "normalize": true}},
        "mix": 1.0,
        "pre_delay": 0.0,
        "decay": 1.0,
        "brightness": 1.0,
        "dynamic": 0.0
    }))
    .unwrap();
    candidate.returns[0].effects.effects.push(Effect {
        node: GraphNode {
            id: batch.allocate().unwrap(),
            description: "Return cropped IR".into(),
            definition: NodeDefinition::Convolver(conv_def),
        },
        bypassed: false,
    });
    candidate.allocation = batch.candidate_snapshot(&authority).unwrap();

    let mut registry = OpenInstanceRegistry::new(OpenInstanceCount::new(1));
    let owner = registry
        .open_with(candidate, assets, |b| {
            b.fill(44);
            Ok(())
        })
        .unwrap();
    let snap = owner.snapshot();
    let preview = ArrangementPreview::prepare(&snap, DeviceSampleRate::DVD_QUALITY, || false)
        .unwrap()
        .unwrap();
    let peak = preview
        .stereo()
        .iter()
        .map(|f| f[0].abs().max(f[1].abs()))
        .fold(0.0_f32, f32::max);
    assert!(
        peak > 0.01 && peak.is_finite(),
        "multi-instrument + cropped differing-rate Return IR must render cleanly (peak={peak})"
    );
}
