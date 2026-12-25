use super::*;

#[test]
fn each_supported_transform_matches_direct_fourier_bins_and_round_trips_in_place() {
    for size in FftSizeOption::ALL {
        let n = size.size();
        assert_eq!(n, 1 << n.trailing_zeros());
        assert!(n.trailing_zeros() as usize <= ROOTS.len());
        let original: Vec<_> = (0..n)
            .map(|i| ((i * 19 % 101) as f32 - 50.0) / 50.0)
            .collect();
        let mut real = original.clone();
        let mut imag = vec![0.0; n];
        let measured = allocation_counter::measure(|| {
            assert!(transform(size, Direction::Forward, &mut real, &mut imag));
        });
        assert_eq!(measured.count_total, 0);
        for bin in [0, 1, 37, n / 2 - 1, n / 2, n - 1] {
            let mut expected = (0.0, 0.0);
            for (index, sample) in original.iter().enumerate() {
                let phase = -std::f64::consts::TAU * (bin * index) as f64 / n as f64;
                let (sine, cosine) = phase.sin_cos();
                expected.0 += f64::from(*sample) * cosine;
                expected.1 += f64::from(*sample) * sine;
            }
            assert!((f64::from(real[bin]) - expected.0).abs() < 0.0001);
            assert!((f64::from(imag[bin]) - expected.1).abs() < 0.0001);
        }
        assert!(transform(size, Direction::Inverse, &mut real, &mut imag));
        for i in 0..n {
            assert!((real[i] / n as f32 - original[i]).abs() < 0.000001);
            assert!((imag[i] / n as f32).abs() < 0.000001);
        }
    }
}

#[test]
fn mismatched_planes_are_rejected_before_mutation() {
    let mut real = [1.0; 511];
    let mut imag = [2.0; 512];
    assert!(!transform(
        FftSizeOption::Fft512,
        Direction::Forward,
        &mut real,
        &mut imag
    ));
    assert_eq!(real, [1.0; 511]);
    assert_eq!(imag, [2.0; 512]);
}

#[test]
fn unlocked_pitch_moves_a_resolved_tone_by_the_authored_octave() {
    for size in FftSizeOption::ALL {
        for (ratio, target) in [(0.5, 2), (1.0, 4), (2.0, 8)] {
            let n = size.size();
            let mut re = vec![0.0; n];
            let mut im = vec![0.0; n];
            let mut memory = vec![0.0; 4 * (n / 2 + 1)];
            let processing = Processing::Pitch {
                ratio,
                freeze: false,
            };
            let mut state = StreamState::default();
            for _ in 0..8 {
                re.fill(0.0);
                im.fill(0.0);
                re[4] = 1.0;
                processing.spectrum(&mut re, &mut im, &mut memory, &mut state);
                let peak = (0..=n / 2)
                    .max_by(|&a, &b| re[a].hypot(im[a]).total_cmp(&re[b].hypot(im[b])))
                    .unwrap();
                assert_eq!(peak, target);
                assert!((re[peak].hypot(im[peak]) - 1.0).abs() < 1e-6);
                assert_eq!((re[n - peak], im[n - peak]), (re[peak], -im[peak]));
            }
        }
    }
}

#[test]
fn unsmeared_blur_reconstructs_the_input_across_every_window_wrap() {
    use crate::quantities::NormalizedValue;
    for size in FftSizeOption::ALL {
        let n = size.size();
        let processing = Processing::Blur {
            temporal: NormalizedValue::MIN,
            frequency: NormalizedValue::MIN,
            freeze: false,
            authored_freeze: false,
        };
        let mut history = vec![0.0; processing.history(size)];
        let mut state = StreamState::default();
        let mut audio = vec![0.0; 16 * n];
        for (i, frame) in audio.as_chunks_mut::<2>().0.iter_mut().enumerate() {
            frame[0] = (0.041 * i as f32).sin();
            frame[1] = -1.0;
        }
        let original = audio.clone();
        for block in audio.chunks_mut(126) {
            channel(
                size,
                processing,
                NormalizedValue::MAX,
                &mut state,
                &mut history,
                block,
                0,
            );
        }
        for i in 2 * n..audio.len() / 2 {
            assert_eq!(audio[2 * i + 1], -1.0);
            assert!(
                (audio[2 * i] - original[2 * (i + 1 - n)]).abs() < 0.0003,
                "{size:?} {i}"
            );
        }
    }
}

#[test]
fn nonfinite_input_leaves_future_fft_blocks_finite() {
    use crate::quantities::NormalizedValue;
    let size = FftSizeOption::Fft512;
    for operation in [
        Processing::Blur {
            temporal: NormalizedValue::MIN,
            frequency: NormalizedValue::MIN,
            freeze: false,
            authored_freeze: false,
        },
        Processing::Pitch {
            ratio: 1.0,
            freeze: false,
        },
    ] {
        let mut history = vec![0.0; operation.history(size)];
        let mut state = StreamState::default();
        let mut audio = vec![0.25; size.size() * 12];
        audio[0] = f32::NAN;
        audio[512] = f32::INFINITY;
        audio[768] = f32::MAX;
        for block in audio.chunks_mut(126) {
            channel(
                size,
                operation,
                NormalizedValue::MAX,
                &mut state,
                &mut history,
                block,
                0,
            );
        }
        assert!(audio.iter().all(|v| v.is_finite()));
        assert!(history.iter().all(|v| v.is_finite()));
        assert!(
            audio[audio.len() / 2..]
                .as_chunks::<2>()
                .0
                .iter()
                .any(|frame| frame[0].abs() > 0.01)
        );
    }
}

#[test]
fn runtime_freeze_before_first_hop_does_not_capture_subsequent_audio() {
    use crate::quantities::NormalizedValue;
    let size = FftSizeOption::Fft512;
    let unfrozen = Processing::Blur {
        temporal: NormalizedValue::MIN,
        frequency: NormalizedValue::MIN,
        freeze: false,
        authored_freeze: false,
    };
    let frozen = Processing::Blur {
        temporal: NormalizedValue::MIN,
        frequency: NormalizedValue::MIN,
        freeze: true,
        authored_freeze: false,
    };
    let mut history = vec![0.0; unfrozen.history(size)];
    let mut state = StreamState::default();

    // Process 64 silent frames unfrozen (before the first 128-frame FFT hop).
    let mut silent_block = vec![0.0_f32; 64 * 2];
    channel(
        size,
        unfrozen,
        NormalizedValue::MAX,
        &mut state,
        &mut history,
        &mut silent_block,
        0,
    );

    // Enable runtime freeze at frame 64, then feed loud audio across frames 64..1024.
    // Because the node started unfrozen, runtime freeze must NOT enter the initial-freeze
    // capture branch and must NOT capture the loud post-freeze audio into `memory`.
    let mut loud = vec![0.0_f32; 960 * 2];
    for (i, frame) in loud.as_chunks_mut::<2>().0.iter_mut().enumerate() {
        frame[0] = (0.07 * i as f32).sin();
    }
    for block in loud.chunks_mut(128) {
        channel(
            size,
            frozen,
            NormalizedValue::MAX,
            &mut state,
            &mut history,
            block,
            0,
        );
    }
    assert!(
        loud.as_chunks::<2>()
            .0
            .iter()
            .all(|frame| frame[0].abs() < 1e-6),
        "runtime freeze enabled before the first FFT hop must lock the pre-freeze spectrum without capturing later audio"
    );

    // Frame-zero runtime freeze on an authored-unfrozen node must also lock immediately
    // without capturing any post-freeze audio.
    let mut f0_history = vec![0.0; frozen.history(size)];
    let mut f0_state = StreamState::default();
    let mut f0_loud = vec![0.0_f32; 1024 * 2];
    for (i, frame) in f0_loud.as_chunks_mut::<2>().0.iter_mut().enumerate() {
        frame[0] = (0.07 * i as f32).sin();
    }
    for block in f0_loud.chunks_mut(128) {
        channel(
            size,
            frozen,
            NormalizedValue::MAX,
            &mut f0_state,
            &mut f0_history,
            block,
            0,
        );
    }
    assert!(
        f0_loud
            .as_chunks::<2>()
            .0
            .iter()
            .all(|frame| frame[0].abs() < 1e-6),
        "frame-zero runtime freeze on an authored-unfrozen SpectralBlur must not capture post-freeze audio"
    );
}

#[test]
fn authored_freeze_at_max_blur_time_releases_cleanly_on_unfreeze() {
    use crate::quantities::NormalizedValue;
    let size = FftSizeOption::Fft512;
    let frozen_max = Processing::Blur {
        temporal: NormalizedValue::MAX,
        frequency: NormalizedValue::MIN,
        freeze: true,
        authored_freeze: true,
    };
    let unfrozen_max = Processing::Blur {
        temporal: NormalizedValue::MAX,
        frequency: NormalizedValue::MIN,
        freeze: false,
        authored_freeze: true,
    };
    let mut history = vec![0.0; frozen_max.history(size)];
    let mut state = StreamState::default();

    // Capture a full window of audio under authored `freeze: true` with `blur_time = 1.0`.
    let mut tone = vec![0.0_f32; 1024 * 2];
    for (i, frame) in tone.as_chunks_mut::<2>().0.iter_mut().enumerate() {
        frame[0] = (0.09 * i as f32).sin() * 0.5;
    }
    for block in tone.chunks_mut(128) {
        channel(
            size,
            frozen_max,
            NormalizedValue::MAX,
            &mut state,
            &mut history,
            block,
            0,
        );
    }

    // Confirm audio stays sustained during silence while frozen.
    let mut frozen_tail = vec![0.0_f32; 1024 * 2];
    for block in frozen_tail.chunks_mut(128) {
        channel(
            size,
            frozen_max,
            NormalizedValue::MAX,
            &mut state,
            &mut history,
            block,
            0,
        );
    }
    assert!(
        frozen_tail
            .as_chunks::<2>()
            .0
            .iter()
            .any(|frame| frame[0].abs() > 0.05),
        "initial freeze at blur_time=1.0 must sustain captured audio"
    );

    // Unfreeze at blur_time=1.0: captured spectrum must release rather than stay stuck forever.
    let mut released = vec![0.0_f32; 2048 * 2];
    for block in released.chunks_mut(128) {
        channel(
            size,
            unfrozen_max,
            NormalizedValue::MAX,
            &mut state,
            &mut history,
            block,
            0,
        );
    }
    assert!(
        released[1024 * 2..]
            .as_chunks::<2>()
            .0
            .iter()
            .all(|frame| frame[0].abs() < 1e-6),
        "unfreezing SpectralBlur at blur_time=1.0 must release the captured spectrum"
    );

    // Also verify early release at frame 256 (after hops 1..2 populated `memory`, before the
    // first full 512-frame window sets `state.frozen = true`).
    let mut early_history = vec![0.0; frozen_max.history(size)];
    let mut early_state = StreamState::default();
    let mut early_tone = vec![0.0_f32; 256 * 2];
    for (i, frame) in early_tone.as_chunks_mut::<2>().0.iter_mut().enumerate() {
        frame[0] = (0.09 * i as f32).sin() * 0.5;
    }
    for block in early_tone.chunks_mut(128) {
        channel(
            size,
            frozen_max,
            NormalizedValue::MAX,
            &mut early_state,
            &mut early_history,
            block,
            0,
        );
    }
    let mut early_released = vec![0.0_f32; 2048 * 2];
    for block in early_released.chunks_mut(128) {
        channel(
            size,
            unfrozen_max,
            NormalizedValue::MAX,
            &mut early_state,
            &mut early_history,
            block,
            0,
        );
    }
    assert!(
        early_released[1024 * 2..]
            .as_chunks::<2>()
            .0
            .iter()
            .all(|frame| frame[0].abs() < 1e-6),
        "early unfreeze at frame 256 with blur_time=1.0 must also clear partially captured memory"
    );
}

#[test]
fn downward_pitch_shift_rejects_negative_instantaneous_frequency_from_dc_bin() {
    let size = FftSizeOption::Fft512;
    let n = size.size();
    let bins = n / 2 + 1;
    let processing = Processing::Pitch {
        ratio: 0.5,
        freeze: false,
    };
    let mut memory = vec![0.0; 4 * bins];
    let mut state = StreamState {
        filled: n,
        was_unfrozen: true,
        ..Default::default()
    };
    // Seed bin 1 with phase +0.9 * pi on hop 1 and -0.9 * pi on hop 2 -> negative true_bin
    // (-0.6), which must NOT round into DC bin 0 when shifted down by ratio=0.5.
    let mut re = vec![0.0; n];
    let mut im = vec![0.0; n];
    re[1] = 1.0;
    processing.spectrum(&mut re, &mut im, &mut memory, &mut state);
    re.fill(0.0);
    im.fill(0.0);
    // Phase jump -0.9*pi from 0 -> deviation = -0.9*pi - pi/2 = -1.4*pi wrapped to +0.6*pi;
    // instead step by -0.8*pi -> deviation = -0.8*pi - 0.5*pi = -1.3*pi -> wait: for true_bin = -0.6:
    // deviation / (pi/2) = -1.6 => deviation = -0.8*pi (in [-pi, pi]!), so ph - prev = step*1 + dev
    // = 0.5*pi - 0.8*pi = -0.3*pi!
    let (s, c) = (-0.3 * std::f32::consts::PI).sin_cos();
    re[1] = c;
    im[1] = s;
    processing.spectrum(&mut re, &mut im, &mut memory, &mut state);
    assert!(
        re[0].abs() < 1e-6 && im[0].abs() < 1e-6,
        "negative instantaneous frequency must not inject spurious DC into bin 0 (got re[0]={}, im[0]={})",
        re[0],
        im[0]
    );
}

#[test]
fn upward_pitch_shift_rejects_above_nyquist_frequency() {
    let size = FftSizeOption::Fft512;
    let n = size.size();
    let bins = n / 2 + 1;
    let processing = Processing::Pitch {
        ratio: 2.0,
        freeze: false,
    };
    let mut memory = vec![0.0; 4 * bins];
    let mut state = StreamState {
        filled: n,
        was_unfrozen: true,
        ..Default::default()
    };
    // Bin 128 with +0.105 bin deviation -> true_bin = 128.105 (~12,010 Hz @ 48 kHz/512);
    // shifting +12 st (ratio = 2.0) yields shifted_bin = 256.21 > n/2 (256), which must be
    // discarded rather than rounded into the real-only Nyquist bin 256.
    let mut re = vec![0.0; n];
    let mut im = vec![0.0; n];
    re[128] = 1.0;
    processing.spectrum(&mut re, &mut im, &mut memory, &mut state);
    re.fill(0.0);
    im.fill(0.0);
    // Expected hop phase advance at k = 128 is 128 * pi/2 = 0 (mod 2pi); adding deviation
    // 0.105 * pi/2 yields true_bin = 128.105 -> shifted_bin = 256.21.
    let (s, c) = (0.105 * std::f32::consts::FRAC_PI_2).sin_cos();
    re[128] = c;
    im[128] = s;
    processing.spectrum(&mut re, &mut im, &mut memory, &mut state);
    let nyquist = n / 2;
    assert!(
        re[nyquist].abs() < 1e-6 && im[nyquist].abs() < 1e-6,
        "above-Nyquist transposed frequency must not round into Nyquist bin {nyquist} (got re={}, im={})",
        re[nyquist],
        im[nyquist]
    );
}
