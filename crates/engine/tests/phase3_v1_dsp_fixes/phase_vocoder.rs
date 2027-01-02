//! Phase vocoder bins and freeze.
use super::*;

// ============================================================================
// Falsifier 5 (A3.5): PhaseVocoder non-bin-centered ratio=1, ratio=0.5, freeze
// ============================================================================
#[test]
fn a3_5_phase_vocoder_preserves_fractional_bins_collisions_and_frozen_bins() {
    let rate = SampleRate::DVD_QUALITY;
    let sr = f64::from(rate.as_f32());
    let n = 512.0;
    let in_bin = 10.37_f64;
    let in_hz = in_bin * sr / n;

    // 1. ratio = 1.0 (0 st) and ratio = 0.5 (-12 st) on a non-bin-centered tone
    for (semi, expected_bin) in [(0.0_f32, in_bin), (-12.0_f32, in_bin * 0.5)] {
        let settings = PhaseVocoderSettings {
            pitch_shift: Semitones::new(semi).unwrap(),
            freeze: false,
            fft_size: FftSizeOption::Fft512,
            mix: norm(1.0),
        };
        let (prepared, mut state, mut history) = prepare_node(
            IrNodeKind::PhaseVocoder { settings },
            rate,
            ExecutionScope::Global,
            ChannelLayout::Stereo,
        );
        let frames = 4096;
        let mut audio = vec![0.0_f32; frames * 2];
        for i in 0..frames {
            let s = (std::f64::consts::TAU * in_hz * i as f64 / sr).sin() as f32;
            audio[i * 2] = s;
            audio[i * 2 + 1] = s;
        }
        for chunk in audio.chunks_mut(128) {
            let mut inputs = [InputBuffer::Unpatched; MAX_INPUTS];
            inputs[0] = InputBuffer::InPlace;
            let mut io = NodeIo {
                assignments: Default::default(),
                auxiliary: [None, None, None],
                out: chunk,
                inputs,
                channels: ChannelLayout::Stereo,
                history: &mut history,
                table: &[],
                timeline: QuantumTimeline::linear(None),
                controls: &[],
                slots: &[],
                samples: &[],
                scripts: Default::default(),
                sampler_maps: Default::default(),
            };
            kernels::phase_vocoder(&prepared, &mut state, &mut io);
        }
        let steady: Vec<f32> = audio[2048 * 2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|f| f[0])
            .collect();
        let expected_hz = expected_bin * sr / n;
        let peak_hz = find_peak_hz(&steady, expected_hz - 200.0, expected_hz + 200.0, 2.0, sr);
        let measured_bin = peak_hz * n / sr;
        assert!(
            (measured_bin - expected_bin).abs() < 0.1,
            "PhaseVocoder semi={semi}: measured bin {measured_bin:.3} drifted from {expected_bin:.3}"
        );
    }

    // 1b. Unity ratio (0 semitones) on sub-bin low frequency (bin 0.5 = 46.875 Hz at FFT 512 / 48 kHz)
    // must preserve 46.875 Hz rather than shifting to 23.4375 Hz.
    {
        let settings = PhaseVocoderSettings {
            pitch_shift: Semitones::new(0.0).unwrap(),
            fft_size: FftSizeOption::Fft512,
            freeze: false,
            mix: norm(1.0),
        };
        let (prepared, mut state, mut history) = prepare_node(
            IrNodeKind::PhaseVocoder { settings },
            rate,
            ExecutionScope::Global,
            ChannelLayout::Stereo,
        );
        let frames = 16_384;
        let mut audio = vec![0.0_f32; frames * 2];
        for i in 0..frames {
            let v = (std::f64::consts::TAU * 46.875 * i as f64 / sr).sin() as f32 * 0.5;
            audio[i * 2] = v;
            audio[i * 2 + 1] = v;
        }
        for chunk in audio.chunks_mut(128) {
            let mut inputs = [InputBuffer::Unpatched; MAX_INPUTS];
            inputs[0] = InputBuffer::InPlace;
            kernels::phase_vocoder(
                &prepared,
                &mut state,
                &mut NodeIo {
                    assignments: Default::default(),
                    auxiliary: [None, None, None],
                    out: chunk,
                    inputs,
                    channels: ChannelLayout::Stereo,
                    history: &mut history,
                    table: &[],
                    timeline: QuantumTimeline::linear(None),
                    controls: &[],
                    slots: &[],
                    samples: &[],
                    scripts: Default::default(),
                    sampler_maps: Default::default(),
                },
            );
        }
        let steady: Vec<f32> = audio[4096 * 2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|f| f[0])
            .collect();
        let wanted = dft_mag_hann(&steady, 46.875, sr);
        let shifted = dft_mag_hann(&steady, 23.4375, sr);
        assert!(
            wanted > 0.2 && wanted > shifted * 10.0,
            "PhaseVocoder unity ratio must preserve 46.875 Hz (bin 0.5): wanted={wanted}, shifted={shifted}"
        );
    }

    // 2. freeze=true must sustain bins k % 4 != 0 (k = 5, 6, 7) equally with k = 8.
    let mut rms_by_bin = Vec::new();
    for k in [5_usize, 6, 7, 8] {
        let settings = PhaseVocoderSettings {
            pitch_shift: Semitones::new(0.0).unwrap(),
            freeze: true,
            fft_size: FftSizeOption::Fft512,
            mix: norm(1.0),
        };
        let (prepared, mut state, mut history) = prepare_node(
            IrNodeKind::PhaseVocoder { settings },
            rate,
            ExecutionScope::Global,
            ChannelLayout::Stereo,
        );
        let frames = 4096;
        let mut audio = vec![0.0_f32; frames * 2];
        let f_hz = k as f64 * sr / n;
        for i in 0..1024 {
            let s = (std::f64::consts::TAU * f_hz * i as f64 / sr).sin() as f32;
            audio[i * 2] = s;
            audio[i * 2 + 1] = s;
        }
        for chunk in audio.chunks_mut(128) {
            let mut inputs = [InputBuffer::Unpatched; MAX_INPUTS];
            inputs[0] = InputBuffer::InPlace;
            let mut io = NodeIo {
                assignments: Default::default(),
                auxiliary: [None, None, None],
                out: chunk,
                inputs,
                channels: ChannelLayout::Stereo,
                history: &mut history,
                table: &[],
                timeline: QuantumTimeline::linear(None),
                controls: &[],
                slots: &[],
                samples: &[],
                scripts: Default::default(),
                sampler_maps: Default::default(),
            };
            kernels::phase_vocoder(&prepared, &mut state, &mut io);
        }
        let frozen_tail: Vec<f32> = audio[2048 * 2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|f| f[0])
            .collect();
        let rms = (frozen_tail
            .iter()
            .map(|s| f64::from(*s).powi(2))
            .sum::<f64>()
            / frozen_tail.len() as f64)
            .sqrt();
        rms_by_bin.push((k, rms));
    }
    let ref_rms = rms_by_bin[3].1;
    assert!(ref_rms > 0.2, "frozen reference bin 8 must sustain loudly");
    for (k, rms) in rms_by_bin {
        let ratio_db = 20.0 * (rms / ref_rms).log10();
        assert!(
            ratio_db.abs() < 1.0,
            "PhaseVocoder frozen bin {k} RMS {rms:.4} diverged {ratio_db:.2} dB from bin 8 ({ref_rms:.4})"
        );
    }

    // 3. Frozen bin 8 must sustain a pure tone without Hann-sidelobe AM modulation sidebands
    // (bins 7 and 9 must stay phase-locked to bin 8, suppressing +/-93.75 Hz sidebands >30 dB).
    {
        let settings = PhaseVocoderSettings {
            pitch_shift: Semitones::new(0.0).unwrap(),
            fft_size: FftSizeOption::Fft512,
            freeze: true,
            mix: norm(1.0),
        };
        let (prepared, mut state, mut history) = prepare_node(
            IrNodeKind::PhaseVocoder { settings },
            rate,
            ExecutionScope::Global,
            ChannelLayout::Stereo,
        );
        let f_carrier = 8.0 * sr / n; // 750 Hz
        let bin_hz = sr / n; // 93.75 Hz
        let mut audio = vec![0.0_f32; 8192 * 2];
        for i in 0..1024 {
            let v = (std::f64::consts::TAU * f_carrier * i as f64 / sr).sin() as f32 * 0.5;
            audio[i * 2] = v;
            audio[i * 2 + 1] = v;
        }
        for chunk in audio.chunks_mut(128) {
            let mut inputs = [InputBuffer::Unpatched; MAX_INPUTS];
            inputs[0] = InputBuffer::InPlace;
            kernels::phase_vocoder(
                &prepared,
                &mut state,
                &mut NodeIo {
                    assignments: Default::default(),
                    auxiliary: [None, None, None],
                    out: chunk,
                    inputs,
                    channels: ChannelLayout::Stereo,
                    history: &mut history,
                    table: &[],
                    timeline: QuantumTimeline::linear(None),
                    controls: &[],
                    slots: &[],
                    samples: &[],
                    scripts: Default::default(),
                    sampler_maps: Default::default(),
                },
            );
        }
        let tail: Vec<f32> = audio[2048 * 2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|f| f[0])
            .collect();
        let carrier = dft_mag_hann(&tail, f_carrier, sr);
        let sb_lo = dft_mag_hann(&tail, f_carrier - bin_hz, sr);
        let sb_hi = dft_mag_hann(&tail, f_carrier + bin_hz, sr);
        let sideband_db = 20.0 * (carrier / sb_lo.max(sb_hi).max(1e-12)).log10();
        assert!(
            carrier > 0.2 && sideband_db > 30.0,
            "PhaseVocoder frozen tone must not AM-modulate at bin spacing (carrier={carrier:.4}, sideband_rej={sideband_db:.1} dB)"
        );
    }

    // 4. Short initial burst confined to the first hop (0..128 samples) followed by silence
    // with freeze=true must capture and sustain the burst rather than freezing silence.
    {
        let settings = PhaseVocoderSettings {
            pitch_shift: Semitones::new(0.0).unwrap(),
            fft_size: FftSizeOption::Fft512,
            freeze: true,
            mix: norm(1.0),
        };
        let (prepared, mut state, mut history) = prepare_node(
            IrNodeKind::PhaseVocoder { settings },
            rate,
            ExecutionScope::Global,
            ChannelLayout::Stereo,
        );
        let mut audio = vec![0.0_f32; 4096 * 2];
        for i in 0..128 {
            let v = (std::f64::consts::TAU * 750.0 * i as f64 / sr).sin() as f32 * 0.5;
            audio[i * 2] = v;
            audio[i * 2 + 1] = v;
        }
        for chunk in audio.chunks_mut(128) {
            let mut inputs = [InputBuffer::Unpatched; MAX_INPUTS];
            inputs[0] = InputBuffer::InPlace;
            kernels::phase_vocoder(
                &prepared,
                &mut state,
                &mut NodeIo {
                    assignments: Default::default(),
                    auxiliary: [None, None, None],
                    out: chunk,
                    inputs,
                    channels: ChannelLayout::Stereo,
                    history: &mut history,
                    table: &[],
                    timeline: QuantumTimeline::linear(None),
                    controls: &[],
                    slots: &[],
                    samples: &[],
                    scripts: Default::default(),
                    sampler_maps: Default::default(),
                },
            );
        }
        let burst_tail_peak = audio[2048 * 2..]
            .iter()
            .fold(0.0_f32, |m, v| m.max(v.abs()));
        // Also verify pre-freeze hops after the captured burst sustain continuously without
        // dipping to silence before `state.frozen` latches at frame 512.
        let pre_freeze_mid_peak = audio[640 * 2..1024 * 2]
            .iter()
            .fold(0.0_f32, |m, v| m.max(v.abs()));
        assert!(
            burst_tail_peak > 0.05 && pre_freeze_mid_peak > 0.05,
            "PhaseVocoder freeze=true must sustain an initial first-hop burst continuously without a pre-freeze dip (tail={burst_tail_peak}, mid={pre_freeze_mid_peak})"
        );
    }

    // 5. Tone arriving only on hop 4 after 3 silent hops with freeze=true must not anchor
    // its frozen phase increment to silent zero phases (opposite-polarity stereo channels
    // must freeze at the exact same frequency and magnitude).
    {
        let settings = PhaseVocoderSettings {
            pitch_shift: Semitones::new(0.0).unwrap(),
            fft_size: FftSizeOption::Fft512,
            freeze: true,
            mix: norm(1.0),
        };
        let (prepared, mut state, mut history) = prepare_node(
            IrNodeKind::PhaseVocoder { settings },
            rate,
            ExecutionScope::Global,
            ChannelLayout::Stereo,
        );
        let mut audio = vec![0.0_f32; 4096 * 2];
        for i in 384..512 {
            let v = (std::f64::consts::TAU * 750.0 * i as f64 / sr).sin() as f32 * 0.5;
            audio[i * 2] = v;
            audio[i * 2 + 1] = -v;
        }
        for chunk in audio.chunks_mut(128) {
            let mut inputs = [InputBuffer::Unpatched; MAX_INPUTS];
            inputs[0] = InputBuffer::InPlace;
            kernels::phase_vocoder(
                &prepared,
                &mut state,
                &mut NodeIo {
                    assignments: Default::default(),
                    auxiliary: [None, None, None],
                    out: chunk,
                    inputs,
                    channels: ChannelLayout::Stereo,
                    history: &mut history,
                    table: &[],
                    timeline: QuantumTimeline::linear(None),
                    controls: &[],
                    slots: &[],
                    samples: &[],
                    scripts: Default::default(),
                    sampler_maps: Default::default(),
                },
            );
        }
        let tail_l: Vec<f32> = audio[2048 * 2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|f| f[0])
            .collect();
        let tail_r: Vec<f32> = audio[2048 * 2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|f| f[1])
            .collect();
        let max_asym = tail_l
            .iter()
            .zip(tail_r.iter())
            .map(|(l, r)| (l + r).abs())
            .fold(0.0_f32, f32::max);
        let peak_l = tail_l.iter().fold(0.0_f32, |m, v| m.max(v.abs()));
        assert!(
            peak_l > 0.05 && max_asym < 1e-4,
            "PhaseVocoder hop-4 freeze after silence must be polarity-invariant (peak_l={peak_l}, max_asym={max_asym})"
        );
    }

    // 6. Non-unity pitch shifts must preserve stereo phase/polarity (R = -L stays anti-phase),
    // including exact half-bin destinations (1781.25 Hz = bin 19 @ 48 kHz/512 shifted -12 st -> 9.5).
    for (shift_st, freq_hz) in [(7.0_f32, 750.0_f64), (-12.0_f32, 1781.25_f64)] {
        let settings = PhaseVocoderSettings {
            pitch_shift: Semitones::new(shift_st).unwrap(),
            fft_size: FftSizeOption::Fft512,
            freeze: false,
            mix: norm(1.0),
        };
        let (prepared, mut state, mut history) = prepare_node(
            IrNodeKind::PhaseVocoder { settings },
            rate,
            ExecutionScope::Global,
            ChannelLayout::Stereo,
        );
        let mut audio = vec![0.0_f32; 4096 * 2];
        for i in 0..4096 {
            let v = (std::f64::consts::TAU * freq_hz * i as f64 / sr).sin() as f32 * 0.5;
            audio[i * 2] = v;
            audio[i * 2 + 1] = -v;
        }
        for chunk in audio.chunks_mut(128) {
            let mut inputs = [InputBuffer::Unpatched; MAX_INPUTS];
            inputs[0] = InputBuffer::InPlace;
            kernels::phase_vocoder(
                &prepared,
                &mut state,
                &mut NodeIo {
                    assignments: Default::default(),
                    auxiliary: [None, None, None],
                    out: chunk,
                    inputs,
                    channels: ChannelLayout::Stereo,
                    history: &mut history,
                    table: &[],
                    timeline: QuantumTimeline::linear(None),
                    controls: &[],
                    slots: &[],
                    samples: &[],
                    scripts: Default::default(),
                    sampler_maps: Default::default(),
                },
            );
        }
        let steady = audio[1024 * 2..].as_chunks::<2>().0;
        let peak_l = steady.iter().fold(0.0_f32, |m, f| m.max(f[0].abs()));
        let max_sum = steady
            .iter()
            .fold(0.0_f32, |m, f| m.max((f[0] + f[1]).abs()));
        assert!(
            peak_l > 0.2 && max_sum < 1e-4,
            "PhaseVocoder non-unity shift {shift_st} st at {freq_hz} Hz must preserve anti-phase stereo polarity (peak_l={peak_l}, max_sum={max_sum})"
        );
    }

    // 7. Steady 440 Hz tone from frame 0 with freeze=true must lock phase increments across two
    // complete FFT windows (hops 4 and 5) so adjacent bins advance at exact 440 Hz without
    // close-frequency beating (~432 Hz vs ~442 Hz from comparing against a partial window).
    {
        let settings = PhaseVocoderSettings {
            pitch_shift: Semitones::new(0.0).unwrap(),
            fft_size: FftSizeOption::Fft512,
            freeze: true,
            mix: norm(1.0),
        };
        let (prepared, mut state, mut history) = prepare_node(
            IrNodeKind::PhaseVocoder { settings },
            rate,
            ExecutionScope::Global,
            ChannelLayout::Stereo,
        );
        let mut audio = vec![0.0_f32; 16_384 * 2];
        for i in 0..1024 {
            let v = (std::f64::consts::TAU * 440.0 * i as f64 / sr).sin() as f32 * 0.5;
            audio[i * 2] = v;
            audio[i * 2 + 1] = v;
        }
        for chunk in audio.chunks_mut(128) {
            let mut inputs = [InputBuffer::Unpatched; MAX_INPUTS];
            inputs[0] = InputBuffer::InPlace;
            kernels::phase_vocoder(
                &prepared,
                &mut state,
                &mut NodeIo {
                    assignments: Default::default(),
                    auxiliary: [None, None, None],
                    out: chunk,
                    inputs,
                    channels: ChannelLayout::Stereo,
                    history: &mut history,
                    table: &[],
                    timeline: QuantumTimeline::linear(None),
                    controls: &[],
                    slots: &[],
                    samples: &[],
                    scripts: Default::default(),
                    sampler_maps: Default::default(),
                },
            );
        }
        let tail: Vec<f32> = audio[4096 * 2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|f| f[0])
            .collect();
        let peak_hz = find_peak_hz(&tail, 420.0, 460.0, 0.5, sr);
        assert!(
            (peak_hz - 440.0).abs() < 1.0,
            "PhaseVocoder frozen 440 Hz tone must lock within 1 Hz without partial-window detuning (got {peak_hz:.2} Hz)"
        );
        let main = dft_mag_hann(&tail, 440.0, sr);
        let beat_lo = dft_mag_hann(&tail, 432.0, sr);
        let beat_hi = dft_mag_hann(&tail, 448.0, sr);
        let beat_rej_db = 20.0 * (main / beat_lo.max(beat_hi).max(1e-12)).log10();
        assert!(
            beat_rej_db > 25.0,
            "PhaseVocoder frozen 440 Hz tone must suppress close-frequency beating (rej={beat_rej_db:.1} dB)"
        );
    }

    // 8. Large upward shift (+24 semitones, 4x) on bin 10 (937.5 Hz @ 48 kHz/512 -> 3750 Hz, bin 40)
    // must collapse Hann sidelobes onto bin 40 rather than emitting sideband images at bins 36/44.
    {
        let settings = PhaseVocoderSettings {
            pitch_shift: Semitones::new(24.0).unwrap(),
            fft_size: FftSizeOption::Fft512,
            freeze: false,
            mix: norm(1.0),
        };
        let (prepared, mut state, mut history) = prepare_node(
            IrNodeKind::PhaseVocoder { settings },
            rate,
            ExecutionScope::Global,
            ChannelLayout::Stereo,
        );
        let f_in = 10.0 * sr / n; // 937.5 Hz
        let f_out = 4.0 * f_in; // 3750 Hz (bin 40)
        let img_lo = 36.0 * sr / n; // 3375 Hz (bin 36)
        let img_hi = 44.0 * sr / n; // 4125 Hz (bin 44)
        let mut audio = vec![0.0_f32; 8192 * 2];
        for i in 0..8192 {
            let v = (std::f64::consts::TAU * f_in * i as f64 / sr).sin() as f32 * 0.5;
            audio[i * 2] = v;
            audio[i * 2 + 1] = v;
        }
        for chunk in audio.chunks_mut(128) {
            let mut inputs = [InputBuffer::Unpatched; MAX_INPUTS];
            inputs[0] = InputBuffer::InPlace;
            kernels::phase_vocoder(
                &prepared,
                &mut state,
                &mut NodeIo {
                    assignments: Default::default(),
                    auxiliary: [None, None, None],
                    out: chunk,
                    inputs,
                    channels: ChannelLayout::Stereo,
                    history: &mut history,
                    table: &[],
                    timeline: QuantumTimeline::linear(None),
                    controls: &[],
                    slots: &[],
                    samples: &[],
                    scripts: Default::default(),
                    sampler_maps: Default::default(),
                },
            );
        }
        let steady: Vec<f32> = audio[2048 * 2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|f| f[0])
            .collect();
        let wanted = dft_mag_hann(&steady, f_out, sr);
        let img = dft_mag_hann(&steady, img_lo, sr).max(dft_mag_hann(&steady, img_hi, sr));
        let img_rej_db = 20.0 * (wanted / img.max(1e-12)).log10();
        assert!(
            wanted > 0.2 && img_rej_db > 25.0,
            "PhaseVocoder +24 st shift must reject bin 36/44 sideband images (wanted={wanted:.4}, rej={img_rej_db:.1} dB)"
        );
    }

    // 9. Large downward shift (-24 semitones, 0.25x) on bin 1 (93.75 Hz @ 48 kHz/512 -> 23.4375 Hz)
    // must preserve the positive sub-bin output energy rather than discarding destination bin 0.
    {
        let settings = PhaseVocoderSettings {
            pitch_shift: Semitones::new(-24.0).unwrap(),
            fft_size: FftSizeOption::Fft512,
            freeze: false,
            mix: norm(1.0),
        };
        let (prepared, mut state, mut history) = prepare_node(
            IrNodeKind::PhaseVocoder { settings },
            rate,
            ExecutionScope::Global,
            ChannelLayout::Stereo,
        );
        let f_in = sr / n; // 93.75 Hz (bin 1)
        let f_out = f_in * 0.25; // 23.4375 Hz
        let mut audio = vec![0.0_f32; 16_384 * 2];
        for i in 0..16_384 {
            let v = (std::f64::consts::TAU * f_in * i as f64 / sr).sin() as f32 * 0.5;
            audio[i * 2] = v;
            audio[i * 2 + 1] = v;
        }
        for chunk in audio.chunks_mut(128) {
            let mut inputs = [InputBuffer::Unpatched; MAX_INPUTS];
            inputs[0] = InputBuffer::InPlace;
            kernels::phase_vocoder(
                &prepared,
                &mut state,
                &mut NodeIo {
                    assignments: Default::default(),
                    auxiliary: [None, None, None],
                    out: chunk,
                    inputs,
                    channels: ChannelLayout::Stereo,
                    history: &mut history,
                    table: &[],
                    timeline: QuantumTimeline::linear(None),
                    controls: &[],
                    slots: &[],
                    samples: &[],
                    scripts: Default::default(),
                    sampler_maps: Default::default(),
                },
            );
        }
        let steady: Vec<f32> = audio[4096 * 2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|f| f[0])
            .collect();
        let low_mag = dft_mag_hann(&steady, f_out, sr);
        assert!(
            low_mag > 0.1,
            "PhaseVocoder -24 st shift on bin 1 must preserve 23.4375 Hz output energy (mag={low_mag:.4})"
        );
    }

    // 9b. Octave-down shift (-12 semitones) on bin 1 (93.75 Hz @ 48 kHz/512 -> 46.875 Hz) must
    // not let real-only DC-bin sign flips corrupt bin 1's phase increment.
    {
        let settings = PhaseVocoderSettings {
            pitch_shift: Semitones::new(-12.0).unwrap(),
            fft_size: FftSizeOption::Fft512,
            freeze: false,
            mix: norm(1.0),
        };
        let (prepared, mut state, mut history) = prepare_node(
            IrNodeKind::PhaseVocoder { settings },
            rate,
            ExecutionScope::Global,
            ChannelLayout::Stereo,
        );
        let f_in = sr / n; // 93.75 Hz (bin 1)
        let f_out = f_in * 0.5; // 46.875 Hz
        let mut audio = vec![0.0_f32; 16_384 * 2];
        for i in 0..16_384 {
            let v = (std::f64::consts::TAU * f_in * i as f64 / sr).sin() as f32;
            audio[i * 2] = v;
            audio[i * 2 + 1] = v;
        }
        for chunk in audio.chunks_mut(128) {
            let mut inputs = [InputBuffer::Unpatched; MAX_INPUTS];
            inputs[0] = InputBuffer::InPlace;
            kernels::phase_vocoder(
                &prepared,
                &mut state,
                &mut NodeIo {
                    assignments: Default::default(),
                    auxiliary: [None, None, None],
                    out: chunk,
                    inputs,
                    channels: ChannelLayout::Stereo,
                    history: &mut history,
                    table: &[],
                    timeline: QuantumTimeline::linear(None),
                    controls: &[],
                    slots: &[],
                    samples: &[],
                    scripts: Default::default(),
                    sampler_maps: Default::default(),
                },
            );
        }
        let steady: Vec<f32> = audio[4096 * 2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|f| f[0])
            .collect();
        let amp_46_875 = dft_mag_hann(&steady, f_out, sr) * 4.0 / steady.len() as f64;
        assert!(
            amp_46_875 > 0.6,
            "PhaseVocoder -12 st shift on bin 1 must produce strong 46.875 Hz tone rather than DC-corrupted detuning (amp={amp_46_875:.4})"
        );
    }

    // 10. Gain continuity around unity pitch: a steady bin-centered sinusoid at 0 st, +0.25 st,
    // and -0.25 st must keep matching RMS within 0.5 dB (no 4/3 = +2.5 dB jump off unity).
    {
        let mut rms_vals = Vec::new();
        for shift_st in [0.0_f32, 0.25_f32, -0.25_f32] {
            let settings = PhaseVocoderSettings {
                pitch_shift: Semitones::new(shift_st).unwrap(),
                fft_size: FftSizeOption::Fft512,
                freeze: false,
                mix: norm(1.0),
            };
            let (prepared, mut state, mut history) = prepare_node(
                IrNodeKind::PhaseVocoder { settings },
                rate,
                ExecutionScope::Global,
                ChannelLayout::Stereo,
            );
            let f_in = 8.0 * sr / n; // 750 Hz (bin 8)
            let mut audio = vec![0.0_f32; 8192 * 2];
            for i in 0..8192 {
                let v = (std::f64::consts::TAU * f_in * i as f64 / sr).sin() as f32 * 0.5;
                audio[i * 2] = v;
                audio[i * 2 + 1] = v;
            }
            for chunk in audio.chunks_mut(128) {
                let mut inputs = [InputBuffer::Unpatched; MAX_INPUTS];
                inputs[0] = InputBuffer::InPlace;
                kernels::phase_vocoder(
                    &prepared,
                    &mut state,
                    &mut NodeIo {
                        assignments: Default::default(),
                        auxiliary: [None, None, None],
                        out: chunk,
                        inputs,
                        channels: ChannelLayout::Stereo,
                        history: &mut history,
                        table: &[],
                        timeline: QuantumTimeline::linear(None),
                        controls: &[],
                        slots: &[],
                        samples: &[],
                        scripts: Default::default(),
                        sampler_maps: Default::default(),
                    },
                );
            }
            let steady: Vec<f32> = audio[2048 * 2..]
                .as_chunks::<2>()
                .0
                .iter()
                .map(|f| f[0])
                .collect();
            let rms = (steady.iter().map(|v| f64::from(*v).powi(2)).sum::<f64>()
                / steady.len() as f64)
                .sqrt();
            rms_vals.push((shift_st, rms));
        }
        let unity_rms = rms_vals[0].1;
        for (shift_st, rms) in rms_vals {
            let diff_db = 20.0 * (rms / unity_rms).log10();
            assert!(
                diff_db.abs() < 0.5,
                "PhaseVocoder steady-tone gain at {shift_st} st ({rms:.4}) diverged {diff_db:.2} dB from unity ({unity_rms:.4})"
            );
        }
    }

    // 11. Odd-bin octave-down shift (bin 17 @ 48 kHz/512, -12 st -> 8.5) must produce stable,
    // starting-phase-invariant RMS without hop-to-hop bin ping-ponging.
    {
        let mut phase_rms = Vec::new();
        for start_phase in [0.0_f64, 0.3, 0.7, 1.3] {
            let settings = PhaseVocoderSettings {
                pitch_shift: Semitones::new(-12.0).unwrap(),
                fft_size: FftSizeOption::Fft512,
                freeze: false,
                mix: norm(1.0),
            };
            let (prepared, mut state, mut history) = prepare_node(
                IrNodeKind::PhaseVocoder { settings },
                rate,
                ExecutionScope::Global,
                ChannelLayout::Stereo,
            );
            let f_in = 17.0 * sr / n;
            let mut audio = vec![0.0_f32; 8192 * 2];
            for i in 0..8192 {
                let v =
                    (std::f64::consts::TAU * f_in * i as f64 / sr + start_phase).sin() as f32 * 0.5;
                audio[i * 2] = v;
                audio[i * 2 + 1] = v;
            }
            for chunk in audio.chunks_mut(128) {
                let mut inputs = [InputBuffer::Unpatched; MAX_INPUTS];
                inputs[0] = InputBuffer::InPlace;
                kernels::phase_vocoder(
                    &prepared,
                    &mut state,
                    &mut NodeIo {
                        assignments: Default::default(),
                        auxiliary: [None, None, None],
                        out: chunk,
                        inputs,
                        channels: ChannelLayout::Stereo,
                        history: &mut history,
                        table: &[],
                        timeline: QuantumTimeline::linear(None),
                        controls: &[],
                        slots: &[],
                        samples: &[],
                        scripts: Default::default(),
                        sampler_maps: Default::default(),
                    },
                );
            }
            let steady: Vec<f32> = audio[2048 * 2..]
                .as_chunks::<2>()
                .0
                .iter()
                .map(|f| f[0])
                .collect();
            let rms = (steady.iter().map(|v| f64::from(*v).powi(2)).sum::<f64>()
                / steady.len() as f64)
                .sqrt();
            phase_rms.push((start_phase, rms));
        }
        let ref_rms = phase_rms[0].1;
        for (start_phase, rms) in phase_rms {
            let diff_db = 20.0 * (rms / ref_rms).log10();
            assert!(
                diff_db.abs() < 0.25,
                "PhaseVocoder bin-17 -12 st RMS must be starting-phase-invariant (phase={start_phase}, rms={rms:.4}, ref={ref_rms:.4}, diff={diff_db:.2} dB)"
            );
        }
    }
}
