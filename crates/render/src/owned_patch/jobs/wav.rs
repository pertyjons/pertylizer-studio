//! Stereo float WAV files.
use super::{JobError, JobStage};
use std::io::{Seek, Write};

fn sink_error(error: impl std::fmt::Display) -> JobError {
    JobError::Execution {
        stage: JobStage::Finalization,
        message: error.to_string(),
    }
}

/// Write captured stereo audio to a sink. Does not open, replace or publish files.
/// Ends with [`JobError::Cancelled`] when `keep_going` answers no.
pub fn write<W: Write + Seek>(
    sink: W,
    rate: perty_core::units::DeviceSampleRate,
    frames: &[[f32; 2]],
    keep_going: impl Fn() -> bool,
) -> Result<(), JobError> {
    let mut writer = hound::WavWriter::new(
        sink,
        hound::WavSpec {
            channels: 2,
            sample_rate: rate.as_u32(),
            bits_per_sample: 32,
            sample_format: hound::SampleFormat::Float,
        },
    )
    .map_err(sink_error)?;
    for block in frames.chunks(4096) {
        if !keep_going() {
            return Err(JobError::Cancelled);
        }
        for &value in block.as_flattened() {
            if !value.is_finite() {
                return Err(sink_error("Non-finite audio"));
            }
            writer.write_sample(value).map_err(sink_error)?;
        }
    }
    writer.finalize().map_err(sink_error)
}
