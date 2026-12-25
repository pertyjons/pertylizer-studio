//! Level meters and loudness.
use super::*;

#[test]
fn level_meter_measures_peak_rms_true_peak_and_bs1770_lufs() {
    let sr = DeviceSampleRate::DVD_QUALITY;
    let mut meter = LevelMeterAnalyzer::new(LevelMeterConfig::default_for(sr)).unwrap();

    // 1. Inter-sample peak detection: 4-sample period pattern [+0.707, +1.0, +1.0, -1.0, -1.0...]
    // Sample peak is 0.0 dBFS (1.0), while the band-limited reconstructed waveform peaks > +2 dBTP!
    let mut isp = Vec::with_capacity(1024 * 2);
    let pattern = [1.0_f32, 1.0, -1.0, -1.0];
    for i in 0..1024 {
        let s = pattern[i % 4];
        isp.push(s);
        isp.push(s);
    }
    meter.push_interleaved_stereo(&isp);
    let r_isp = meter.reading();
    assert!(r_isp.clipped[0] && r_isp.clipped[1]);
    assert!(
        r_isp.true_peak_db[0] > r_isp.peak_db[0] + 1.5,
        "4x true peak ({:.2} dBTP) must detect inter-sample overshoot above {:.2} dBFS",
        r_isp.true_peak_db[0],
        r_isp.peak_db[0]
    );

    // 2. ITU-R BS.1770 loudness calibration: stereo 1 kHz sine at -20 dBFS amplitude (0.1)
    // has exact RMS -23.01 dBFS per channel, summed stereo power = -20.0 dB -> ~ -20.0 LUFS!
    meter.reset();
    let amp = 0.1_f32; // -20 dBFS peak
    let tone = sine_stereo(1000.0, sr.as_u32(), sr.as_u32() as usize, amp, amp);
    meter.push_interleaved_stereo(&tone);
    let r = meter.reading();
    assert!(
        (r.peak_db[0] - (-20.0)).abs() < 0.1,
        "peak={}",
        r.peak_db[0]
    );
    assert!((r.rms_db[0] - (-23.01)).abs() < 0.15, "rms={}", r.rms_db[0]);
    assert!(
        (r.momentary_lufs - (-20.0)).abs() < 0.15,
        "momentary LUFS for -20 dBFS stereo 1 kHz sine should match BS.1770 (-20.00 ± 0.15), got {:.3}",
        r.momentary_lufs
    );
    assert!(
        (r.integrated_lufs - (-20.0)).abs() < 0.15,
        "integrated LUFS should match BS.1770 (-20.00 ± 0.15), got {:.3}",
        r.integrated_lufs
    );
}

#[test]
fn level_meter_integrated_lufs_histogram_updates_continuously_without_freezing() {
    let sr = DeviceSampleRate::DVD_QUALITY;
    let mut meter = LevelMeterAnalyzer::new(LevelMeterConfig::default_for(sr)).unwrap();

    // Feed 1 second of -26 dBFS stereo 1 kHz sine (~ -26 LUFS).
    let quiet = sine_stereo(1000.0, sr.as_u32(), sr.as_u32() as usize, 0.05, 0.05);
    meter.push_interleaved_stereo(&quiet);
    let lufs_quiet = meter.reading().integrated_lufs;
    assert!(
        (lufs_quiet - (-26.0)).abs() < 1.0,
        "initial integrated LUFS should be ~-26.0, got {lufs_quiet:.2}"
    );

    // Feed 2 seconds of -10 dBFS stereo 1 kHz sine (~ -10 LUFS).
    // With two-stage BS.1770 gating (-10 LU relative gate), the quiet -26 LUFS blocks are
    // gated out once the ungated mean rises above -16 LUFS, so integrated LUFS converges near -10!
    let loud = sine_stereo(
        1000.0,
        sr.as_u32(),
        2 * sr.as_u32() as usize,
        0.3162,
        0.3162,
    );
    meter.push_interleaved_stereo(&loud);
    let lufs_loud = meter.reading().integrated_lufs;
    assert!(
        (lufs_loud - (-10.0)).abs() < 1.0,
        "integrated LUFS should converge to ~-10.0 after loud passage gates quiet blocks, got {lufs_loud:.2}"
    );
}

#[test]
fn level_meter_peak_hold_timing_is_independent_of_chunk_size() {
    let sr = DeviceSampleRate::DVD_QUALITY;
    let total_frames = sr.as_u32() as usize * 3; // 3.0 seconds total
    let mut signal = vec![0.0_f32; total_frames];
    signal[0] = 1.0; // 0 dBFS impulse at frame 0, followed by 3.0s silence.

    let cfg = LevelMeterConfig::default_for(sr); // 1.5s hold, 18 dB/s decay
    let mut single_chunk = LevelMeterAnalyzer::new(cfg).unwrap();
    single_chunk.push_mono(&signal);

    let mut small_chunks = LevelMeterAnalyzer::new(cfg).unwrap();
    for chunk in signal.chunks(128) {
        small_chunks.push_mono(chunk);
    }

    let hold_single = single_chunk.reading().peak_hold_db[0];
    let hold_small = small_chunks.reading().peak_hold_db[0];
    assert!(
        (hold_single - hold_small).abs() < 1e-3,
        "peak-hold must be chunk-size independent: single={hold_single:.3} vs small={hold_small:.3}"
    );
    // After 1.5s hold + 1.5s decay at 18 dB/s, peak hold should sit at ~ -27.0 dBFS.
    assert!(
        (hold_single - (-27.0)).abs() < 0.2,
        "expected ~-27.0 dBFS after 1.5s hold + 1.5s decay, got {hold_single:.3}"
    );
}
