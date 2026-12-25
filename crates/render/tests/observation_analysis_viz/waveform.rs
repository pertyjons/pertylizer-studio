//! Waveform overview levels.
use super::*;

#[test]
fn waveform_mipmap_preserves_isolated_transient_across_coarse_zoom() {
    let mut pcm = vec![0.0_f32; 100_000];
    pcm[50_000] = 0.95;
    pcm[50_001] = -0.85;
    let mipmap = WaveformMipmap::build(&pcm, 1).unwrap();
    assert!(mipmap.level_count() > 5);

    let mut buckets = Vec::new();
    mipmap
        .query_range(0, 0, 100_000, 100, &mut buckets)
        .unwrap();
    assert_eq!(buckets.len(), 100);
    assert!((buckets[50].max - 0.95).abs() < 1e-5);
    assert!((buckets[50].min - (-0.85)).abs() < 1e-5);
    assert_eq!(buckets[10].max, 0.0);

    // Invalid channel fails explicitly.
    assert!(matches!(
        mipmap.query_range(1, 0, 100, 10, &mut buckets),
        Err(AnalysisError::OutOfDomain { field: "channel" })
    ));
}

#[test]
fn waveform_mipmap_excludes_out_of_range_spikes_and_computes_exact_weighted_rms() {
    // 1. Partial-boundary isolation: full-scale spike at frame 0 must NOT leak into [1, 16).
    let mut pcm = vec![0.0_f32; 64];
    pcm[0] = 1.0;
    pcm[16] = -1.0;
    let mipmap = WaveformMipmap::build(&pcm, 1).unwrap();
    let mut buckets = Vec::new();
    mipmap.query_range(0, 1, 16, 1, &mut buckets).unwrap();
    assert_eq!(buckets.len(), 1);
    assert_eq!(buckets[0].min, 0.0);
    assert_eq!(buckets[0].max, 0.0);
    assert_eq!(buckets[0].rms, 0.0);

    // 2. Exact frame-weighted RMS across unequal tail bucket:
    // 16 silent frames followed by 1 full-scale frame -> exact RMS = sqrt(1 / 17).
    let mut weighted = vec![0.0_f32; 17];
    weighted[16] = 1.0;
    let mipmap_w = WaveformMipmap::build(&weighted, 1).unwrap();
    mipmap_w.query_range(0, 0, 17, 1, &mut buckets).unwrap();
    let expected_rms = (1.0_f32 / 17.0_f32).sqrt();
    assert!(
        (buckets[0].rms - expected_rms).abs() < 1e-5,
        "expected exact frame-weighted RMS {expected_rms:.6}, got {:.6}",
        buckets[0].rms
    );
}
