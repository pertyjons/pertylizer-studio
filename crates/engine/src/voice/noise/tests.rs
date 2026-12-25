use super::*;
#[test]
fn noise_colours_are_repeatable_and_have_distinct_spectral_slopes() {
    let seed = VoiceNoiseSeed::new(123);
    let (brown_pole, brown_gain) = ColorNoiseState::brown_coeffs(44_100.0);
    let roughness = |color| {
        let mut state = ColorNoiseState::new(seed);
        let mut energy = 0.0_f64;
        let mut difference = 0.0_f64;
        let mut previous = 0.0_f64;
        for _ in 0..32_768 {
            let sample = f64::from(state.sample(color, 44_100.0, brown_pole, brown_gain));
            assert!((-1.0..=1.0).contains(&sample));
            energy += sample * sample;
            difference += (sample - previous).powi(2);
            previous = sample;
        }
        assert!(energy > 0.0);
        let mut fresh = ColorNoiseState::new(seed);
        state.reset();
        for _ in 0..256 {
            assert_eq!(
                state.sample(color, 44_100.0, brown_pole, brown_gain),
                fresh.sample(color, 44_100.0, brown_pole, brown_gain)
            );
        }
        difference / energy
    };
    let slopes = [
        NoiseColor::Brown,
        NoiseColor::Pink,
        NoiseColor::White,
        NoiseColor::Blue,
        NoiseColor::Violet,
    ]
    .map(roughness);
    assert!(
        slopes.windows(2).all(|pair| pair[0] < pair[1]),
        "{slopes:?}"
    );
    assert_ne!(roughness(NoiseColor::Lfsr), roughness(NoiseColor::Chip));
}
