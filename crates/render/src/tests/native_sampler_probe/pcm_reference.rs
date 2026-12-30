//! Independent linear/clamped PCM observation, not the production preparer.
use perty_project::assets::{CanonicalAsset, PcmPreparationAlgorithm, PcmPreparationProfile};

fn rounding_cell_contains(observed: f32, reference: f64, error: f64) -> bool {
    if !observed.is_finite() || !reference.is_finite() {
        return false;
    }
    let value = f64::from(observed);
    let down = observed.next_down();
    let up = observed.next_up();
    let previous = if down.is_finite() {
        f64::from(down)
    } else {
        value - (f64::from(up) - value)
    };
    let next = if up.is_finite() {
        f64::from(up)
    } else {
        value + (value - f64::from(down))
    };
    let lower = (previous + value) / 2.0;
    let upper = (value + next) / 2.0;
    reference >= lower - error && reference <= upper + error
}

pub(super) fn matches_linear_source(
    source: &CanonicalAsset,
    profile: PcmPreparationProfile,
    observed: &[f32],
) -> bool {
    let PcmPreparationAlgorithm::LinearClampedV1 = profile.algorithm();
    let Some(shape) = source.pcm_shape() else {
        return false;
    };
    let Some(payload) = source.bytes().get(24..) else {
        return false;
    };
    let (scalars, trailing) = payload.as_chunks::<4>();
    let channels = usize::try_from(shape.channels().as_u32()).unwrap();
    let frames = usize::try_from(shape.frames().as_u64()).unwrap();
    if !trailing.is_empty()
        || channels == 0
        || frames == 0
        || frames.checked_mul(channels) != Some(scalars.len())
    {
        return false;
    }
    let target = profile.rate().as_u32();
    let mut source_frame = 0_u64;
    let mut remainder = 0_u64;
    let mut actual = observed.iter();
    while source_frame < shape.frames().as_u64() {
        let left = usize::try_from(source_frame).unwrap();
        let right = (left + 1).min(frames - 1);
        for channel in 0..channels {
            let a = f32::from_le_bytes(scalars[left * channels + channel]);
            let b = f32::from_le_bytes(scalars[right * channels + channel]);
            let Some(&sample) = actual.next() else {
                return false;
            };
            if !a.is_finite() || !b.is_finite() || !sample.is_finite() {
                return false;
            }
            if remainder == 0 || a.to_bits() == b.to_bits() {
                if sample.to_bits() != a.to_bits() {
                    return false;
                }
            } else {
                let fraction = u32::try_from(remainder).unwrap();
                let weighted = (f64::from(a) * f64::from(target - fraction)
                    + f64::from(b) * f64::from(fraction))
                    / f64::from(target);
                let scale = f64::from(a).abs().max(f64::from(b).abs());
                let error = 16.0 * f64::EPSILON * scale;
                if !rounding_cell_contains(sample, weighted, error) {
                    return false;
                }
            }
        }
        let advanced = remainder + u64::from(shape.rate().as_device_rate().as_u32());
        source_frame += advanced / u64::from(target);
        remainder = advanced % u64::from(target);
    }
    actual.next().is_none()
}

#[cfg(test)]
mod tests {
    use super::*;
    use perty_core::units::DeviceSampleRate;
    use perty_project::assets::{PcmShape, SourceChannelCount, SourceFrameCount, SourceSampleRate};

    fn canonical(
        values: &[f32],
        channels: SourceChannelCount,
        rate: SourceSampleRate,
    ) -> CanonicalAsset {
        let channels_count = usize::try_from(channels.as_u32()).unwrap();
        assert_eq!(values.len() % channels_count, 0);
        let frames =
            SourceFrameCount::try_from(u64::try_from(values.len() / channels_count).unwrap())
                .unwrap();
        CanonicalAsset::from_pcm(PcmShape::new(rate, channels, frames), values).unwrap()
    }
    fn mono(values: &[f32], rate: DeviceSampleRate) -> CanonicalAsset {
        canonical(
            values,
            SourceChannelCount::try_from(1).unwrap(),
            SourceSampleRate::try_from(rate).unwrap(),
        )
    }
    fn profile(rate: DeviceSampleRate) -> PcmPreparationProfile {
        PcmPreparationProfile::linear_clamped_v1(rate).unwrap()
    }

    #[test]
    fn hand_written_mono_images_and_interpolation_only_corruption_are_distinguished() {
        let source = mono(&[0.0, 1.0, 0.0], DeviceSampleRate::new(2).unwrap());
        let up = profile(DeviceSampleRate::new(4).unwrap());
        let image = [0.0, 0.5, 1.0, 0.5, 0.0, 0.0];
        assert!(matches_linear_source(&source, up, &image));
        let mut corrupted = image;
        corrupted[1] = 0.25; // Source-grid values remain unchanged.
        assert!(!matches_linear_source(&source, up, &corrupted));
        let wrong_source = mono(&[0.0, -1.0, 0.0], DeviceSampleRate::new(2).unwrap());
        assert!(!matches_linear_source(&wrong_source, up, &image));
        assert!(matches_linear_source(
            &source,
            profile(DeviceSampleRate::new(3).unwrap()),
            &[0.0, 2.0 / 3.0, 2.0 / 3.0, 0.0, 0.0]
        ));
        let down = mono(&[0.0, 1.0, 0.0, -1.0], DeviceSampleRate::new(4).unwrap());
        assert!(matches_linear_source(
            &down,
            profile(DeviceSampleRate::new(2).unwrap()),
            &[0.0, 0.0]
        ));
        assert!(matches_linear_source(
            &down,
            profile(DeviceSampleRate::new(3).unwrap()),
            &[0.0, 2.0 / 3.0, -2.0 / 3.0]
        ));
    }

    #[test]
    fn interleaved_channels_clamped_tail_and_wrong_lengths_are_checked() {
        let source = canonical(
            &[0.0, 10.0, 1.0, 11.0],
            SourceChannelCount::try_from(2).unwrap(),
            SourceSampleRate::try_from(DeviceSampleRate::new(1).unwrap()).unwrap(),
        );
        let target = profile(DeviceSampleRate::new(2).unwrap());
        let image = [0.0, 10.0, 0.5, 10.5, 1.0, 11.0, 1.0, 11.0];
        assert!(matches_linear_source(&source, target, &image));
        assert!(!matches_linear_source(&source, target, &image[..6]));
        let mut extended = image.to_vec();
        extended.extend_from_slice(&[1.0, 11.0]);
        assert!(!matches_linear_source(&source, target, &extended));
        assert!(!matches_linear_source(
            &source,
            target,
            &[10.0, 0.0, 10.5, 0.5, 11.0, 1.0, 11.0, 1.0]
        ));
    }

    #[test]
    fn source_grid_and_flat_regions_preserve_signed_zero_bits() {
        let target = profile(DeviceSampleRate::new(4).unwrap());
        let mixed = mono(&[-0.0, 0.0], DeviceSampleRate::new(2).unwrap());
        assert!(matches_linear_source(
            &mixed,
            target,
            &[-0.0, 0.0, 0.0, 0.0]
        ));
        assert!(!matches_linear_source(&mixed, target, &[0.0; 4]));
        let flat = mono(&[-0.0, -0.0], DeviceSampleRate::new(2).unwrap());
        assert!(matches_linear_source(&flat, target, &[-0.0; 4]));
        assert!(!matches_linear_source(
            &flat,
            target,
            &[-0.0, 0.0, -0.0, -0.0]
        ));
    }

    #[test]
    fn subnormal_extreme_and_cancelling_values_have_finite_rounding_cells() {
        let tiny = f32::from_bits(1);
        let source = mono(&[0.0, tiny], DeviceSampleRate::new(1).unwrap());
        assert!(matches_linear_source(
            &source,
            profile(DeviceSampleRate::new(2).unwrap()),
            &[0.0, 0.0, tiny, tiny]
        ));
        let extreme = mono(&[f32::MAX, -f32::MAX], DeviceSampleRate::new(2).unwrap());
        let target = profile(DeviceSampleRate::new(3).unwrap());
        assert!(matches_linear_source(
            &extreme,
            target,
            &[f32::MAX, -(f32::MAX / 3.0), -f32::MAX]
        ));
        assert!(!matches_linear_source(&extreme, target, &[f32::MAX; 3]));
        assert!(!matches_linear_source(
            &extreme,
            target,
            &[f32::INFINITY; 3]
        ));
        assert!(!matches_linear_source(&extreme, target, &[f32::NAN; 3]));
        let right = f32::from_bits(13.0_f32.to_bits() + 1);
        let cancellation = mono(&[-147.0, right], DeviceSampleRate::new(147).unwrap());
        // Nearest binary32 to the exact rational 147 / (160 * 2^20).
        let residual = f32::from_bits(0x356b_3333);
        assert!(matches_linear_source(
            &cancellation,
            profile(DeviceSampleRate::new(160).unwrap()),
            &[-147.0, residual, right]
        ));
        assert!(!matches_linear_source(
            &cancellation,
            profile(DeviceSampleRate::new(160).unwrap()),
            &[-147.0, 0.01, right]
        ));
    }

    #[test]
    fn arithmetic_envelope_and_extreme_outer_cells_are_active_and_bounded() {
        let right = f32::from_bits(0x3f80_0001); // 1 + 2^-23.
        let source = mono(&[-146.0, right], DeviceSampleRate::new(146).unwrap());
        let target = profile(DeviceSampleRate::new(147).unwrap());
        // Binary64 interpolation can produce this binary32 image. The weighted
        // rational reference is outside its zero-envelope rounding cell.
        let observed = f32::from_bits(0x33fe_422c);
        assert!(matches_linear_source(
            &source,
            target,
            &[-146.0, observed, right]
        ));
        let outside = f32::from_bits(0x33fe_432c);
        assert!(!matches_linear_source(
            &source,
            target,
            &[-146.0, outside, right]
        ));
        for extreme in [f32::MAX, -f32::MAX] {
            assert!(rounding_cell_contains(extreme, f64::from(extreme), 0.0));
            assert!(!rounding_cell_contains(
                extreme,
                2.0 * f64::from(extreme),
                0.0
            ));
        }
    }
}
