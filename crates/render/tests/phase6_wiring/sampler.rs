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
