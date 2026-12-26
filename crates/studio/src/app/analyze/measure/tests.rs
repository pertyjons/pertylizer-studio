use super::*;

fn interval(samples: Vec<[f32; 2]>, bounds: std::ops::Range<usize>) -> Interval {
    Interval {
        clip: Arc::new(Clip {
            sample: None,
            loop_range: None,
            sample_revision: None,
            mono: false,
            receipt: None,
            rate: DeviceSampleRate::DVD_QUALITY,
            label: "Tone".into(),
            samples,
            state: Phase::Held,
            source: None,
            missed: FrameCount::ZERO,
            truncated: false,
        }),
        bounds,
        frozen: true,
    }
}

fn close(value: &Value, expected: f64) {
    let actual = value.as_f64().unwrap_or(f64::NAN);
    assert!((actual - expected).abs() < 0.05, "{actual}, not {expected}");
}

/// A second of silence, then one of a tone that is 6 dB quieter on the right.
fn tone() -> Vec<[f32; 2]> {
    (0..96_000)
        .map(|i| {
            let v = if i < 48_000 {
                0.
            } else {
                (i as f32 * std::f32::consts::TAU / 48.).sin() * 0.5
            };
            [v, v * 0.5]
        })
        .collect()
}

#[test]
fn a_known_tone_has_known_numbers() -> Result<(), Error> {
    let whole = interval(tone(), 0..96_000).measure(4)?;
    close(&whole["seconds"], 2.);
    close(&whole["peak_dbfs"][0], -6.02);
    close(&whole["peak_dbfs"][1], -12.04);
    close(&whole["rms_dbfs"][0], -12.04);
    close(&whole["stereo"]["left_over_right_db"], 6.02);
    close(&whole["stereo"]["correlation"], 1.);
    assert_eq!(whole["clipped_samples"], json!([0, 0]));
    assert!(whole["lufs"]["momentary"].is_number());
    assert!(whole["lufs"]["short_term"].is_null());
    let curve = &whole["curve"];
    close(&curve["step_seconds"], 0.5);
    assert_eq!(curve["left_rms_dbfs"].as_array().map(Vec::len), Some(4));
    close(&curve["left_rms_dbfs"][1], FLOOR);
    close(&curve["left_rms_dbfs"][2], -9.03);
    close(&curve["right_rms_dbfs"][3], -15.05);

    let part = interval(tone(), 48_000..96_000).measure(1)?;
    close(&part["start_seconds"], 1.);
    close(&part["rms_dbfs"][0], -9.03);
    Ok(())
}

#[test]
fn faults_are_counted_and_silence_has_no_stereo_image() -> Result<(), Error> {
    let mut samples = vec![[0.1, 0.]; 480];
    samples[7] = [1.5, f32::NAN];
    let faulty = interval(samples, 0..480);
    let read = faulty.measure(STEPS)?;
    assert_eq!(read["invalid_samples"], 1);
    assert_eq!(read["clipped_samples"][0], 1);
    close(&read["offset"][0], 0.103);
    assert!(faulty.wav().is_err());

    let silence = interval(vec![[0.; 2]; 480], 0..480).measure(1)?;
    assert!(silence["stereo"].is_null());
    assert!(interval(Vec::new(), 0..0).measure(1).is_err());
    Ok(())
}

#[test]
fn the_longest_curve_fits_and_the_sound_is_the_interval() -> Result<(), Error> {
    let part = interval(tone(), 48_000..48_480);
    assert!(
        interval(tone(), 0..96_000)
            .measure(usize::MAX)?
            .to_string()
            .len()
            < 12_000
    );
    let wav = part.wav()?;
    assert!(wav.starts_with(b"RIFF") && wav.len() >= part.wav_bytes());
    let last = tone()[48_479][1].to_le_bytes();
    assert!(wav.ends_with(&last));
    Ok(())
}
