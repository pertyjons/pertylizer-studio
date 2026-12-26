use super::*;
use crate::app::analyze::readings::tests::{capture, tone};

fn whole(clip: Arc<Clip>, against: Option<Arc<Selection>>) -> Selection {
    Selection {
        channel: Channel::Mid,
        bounds: 0..clip.samples.len(),
        clip,
        against,
    }
}

fn close(value: &Value, expected: f64) {
    let actual = value.as_f64().unwrap_or(f64::NAN);
    assert!((actual - expected).abs() < 0.05, "{actual}, not {expected}");
}

#[test]
fn a_known_tone_has_known_numbers() -> Result<(), Error> {
    let report = whole(capture(tone(1.), None), None).report(4, false)?;
    close(&report["seconds"], 2.);
    close(&report["peak_dbfs"][0], -6.02);
    close(&report["rms_dbfs"][0], -12.04);
    close(&report["stereo"]["left_over_right_db"], 6.02);
    close(&report["stereo"]["correlation"], 1.);
    assert!(report["lufs"]["momentary"].is_number());
    assert!(report["lufs"]["short_term"].is_null());
    assert_eq!(report["onsets"], json!({"count":1,"seconds":[1.0]}));
    let curve = &report["curve"];
    close(&curve["step_seconds"], 0.5);
    assert_eq!(curve["left_rms_dbfs"].as_array().map(Vec::len), Some(4));
    close(&curve["left_rms_dbfs"][1], FLOOR);
    close(&curve["left_rms_dbfs"][2], -9.03);
    close(&curve["right_rms_dbfs"][3], -15.05);
    close(&report["tone"]["pitch"]["hz"], 1000.);
    assert!(report["song"].is_null());

    let mut part = whole(capture(tone(1.), None), None);
    part.bounds = 48_000..96_000;
    let report = part.report(1, false)?;
    close(&report["start_seconds"], 1.);
    close(&report["rms_dbfs"][0], -9.03);
    part.bounds = 0..0;
    assert!(part.report(1, false).is_err());
    Ok(())
}

#[test]
fn a_comparison_reports_the_change() -> Result<(), Error> {
    let song = || {
        Some(Song {
            first: 3,
            starts: vec![0, 48_000],
        })
    };
    let a = Arc::new(whole(capture(tone(1.), song()), None));
    let b = whole(capture(tone(0.5), song()), Some(a));
    let report = b.report(2, true)?;
    let change = &report["change_from_reference"];
    close(&change["rms_db"][0], -6.02);
    close(&change["octaves_from_31_hz_db"][5], -6.02);
    close(&change["curve"]["left_rms_db"][0], 0.);
    close(&change["curve"]["left_rms_db"][1], -6.02);
    assert_eq!(change["same_place"]["identical"], false);
    close(&report["reference"]["peak_dbfs"][0], -6.02);
    assert_eq!(
        report["song"]["bar_and_seconds"],
        json!([[3, 0.0], [4, 1.0]])
    );
    assert!(b.report(2, false)?["reference"].is_null());
    Ok(())
}

#[cfg(target_os = "linux")]
#[test]
fn the_largest_comparison_fits_one_reply() -> Result<(), Error> {
    // Loud and faulty throughout, so that every list is full.
    let noisy = |gain: f32| -> Vec<[f32; 2]> {
        (0..480_000_u32)
            .map(|i| {
                let on = (i / 4800) % 2 == 0;
                let v = (i as f32 * std::f32::consts::TAU / 48.).sin() * 0.1234 * gain;
                let click = if i % 9000 == 6000 { 0.9 } else { 0. };
                if on { [v + click, -v] } else { [click, 0.] }
            })
            .collect()
    };
    let song = || {
        Some(Song {
            first: 9000,
            starts: (0..60).map(|bar| bar * 8000).collect(),
        })
    };
    let a = Arc::new(whole(capture(noisy(1.), song()), None));
    let interval = Interval {
        selection: whole(capture(noisy(0.77), song()), Some(a)),
        frozen: true,
    };
    let report = interval.measure(usize::MAX, true)?;
    assert_eq!(
        report["curve"]["left_rms_dbfs"].as_array().map(Vec::len),
        Some(STEPS)
    );
    let escaped = Value::String(report.to_string()).to_string().len();
    assert!(escaped < 15 * 1024, "{escaped}");
    let wav = interval.wav()?;
    assert!(wav.starts_with(b"RIFF") && wav.len() >= interval.wav_bytes());
    Ok(())
}
