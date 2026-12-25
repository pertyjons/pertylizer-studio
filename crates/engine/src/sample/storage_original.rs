//! Frozen ea7c476a PCM constructor; import/caller/visibility adapters only.
use super::*;
impl PreparedSample {
    pub(super) fn prepare_original(
        frames: Vec<f32>,
        channels: ChannelLayout,
        rate: SampleRate,
    ) -> Result<Self, SampleError> {
        let width = channels.channels();
        if frames.is_empty() {
            return Err(SampleError::Empty);
        }
        if !frames.len().is_multiple_of(width) {
            return Err(SampleError::RaggedFrames {
                samples: frames.len(),
                channels,
            });
        }
        let count = frames.len() / width;
        let Ok(count) = u32::try_from(count) else {
            return Err(SampleError::TooLong { frames: count });
        };
        let mut hash = 0xcbf2_9ce4_8422_2325_u64;
        for (index, value) in frames.iter().copied().enumerate() {
            if !value.is_finite() {
                return Err(SampleError::NotFinite { index, value });
            }
            for byte in value.to_bits().to_le_bytes() {
                hash ^= u64::from(byte);
                hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
            }
        }
        Ok(Self {
            frames: Arc::from(frames),
            channels,
            frame_count: SampleFrame::new(count),
            rate,
            digest: SampleDigest(hash),
        })
    }
}
