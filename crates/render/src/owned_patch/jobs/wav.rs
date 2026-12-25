//! WAV-only publication under the shared job custody and durability journal.
use super::{Context, PcmShape};
use perty_project::authoring::jobs::*;
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::{BufWriter, Read, Seek, SeekFrom, Write},
    path::PathBuf,
};

#[derive(Debug, Clone, Copy)]
pub struct WavArtifact {
    pub digest: OutputDigest,
    pub bytes: JobBytes,
}
fn sink_error(error: impl std::fmt::Display) -> JobError {
    JobError::Execution {
        stage: JobStage::Finalization,
        message: error.to_string(),
    }
}
pub(super) fn publish(
    context: &Context,
    shape: PcmShape,
    samples: &[f32],
    create_new: bool,
) -> Result<WavArtifact, JobError> {
    context.progress(JobProgress {
        stage: JobStage::Finalization,
        unit: WorkUnit::Frames,
        completed: WorkCount::new(0),
        total: Some(WorkCount::new(
            usize::try_from(shape.frames().as_u64()).map_err(sink_error)?,
        )),
    })?;
    let outputs = context.outputs()?;
    let [output] = outputs.as_slice() else {
        return Err(JobError::State);
    };
    let mut random = [0_u8; 16];
    getrandom::fill(&mut random).map_err(sink_error)?;
    let temporary: PathBuf = output.with_file_name(format!(
        ".pertylizer-native-{:032x}.wav.tmp",
        u128::from_le_bytes(random)
    ));
    let mut file = context.create_temporary(temporary.clone())?;
    match std::fs::metadata(output) {
        Ok(metadata) => file.set_permissions(metadata.permissions())?,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    let mut buffered = BufWriter::new(&mut file);
    let mut writer = hound::WavWriter::new(
        &mut buffered,
        hound::WavSpec {
            channels: u16::try_from(shape.channels().as_u32()).map_err(sink_error)?,
            sample_rate: shape.rate().as_device_rate().as_u32(),
            bits_per_sample: 32,
            sample_format: hound::SampleFormat::Float,
        },
    )
    .map_err(sink_error)?;
    for block in samples.chunks(512) {
        context.checkpoint()?;
        for sample in block {
            writer.write_sample(*sample).map_err(sink_error)?;
        }
    }
    writer.finalize().map_err(sink_error)?;
    buffered.flush()?;
    drop(buffered);
    file.sync_all()?;
    let bytes = JobBytes::new(usize::try_from(file.metadata()?.len()).map_err(sink_error)?);
    file.seek(SeekFrom::Start(0))?;
    let mut hash = Sha256::new();
    let mut buffer = [0_u8; 16_384];
    loop {
        context.checkpoint()?;
        let count = file.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        hash.update(&buffer[..count]);
    }
    let digest = OutputDigest::from_sha256(hash.finalize().into());
    drop(file);
    context.outputs_prepared(&outputs)?;
    context.output_details(output, digest, bytes)?;
    context.progress(JobProgress {
        stage: JobStage::Publication,
        unit: WorkUnit::Frames,
        completed: WorkCount::new(0),
        total: None,
    })?;
    context.begin_publication()?;
    context.publication_started(output)?;
    let published = if create_new {
        std::fs::hard_link(&temporary, output)
    } else {
        std::fs::rename(&temporary, output)
    };
    if let Err(error) = published {
        context.publication_observed(output, PublicationOutcome::Failed(error.to_string()))?;
        return Err(error.into());
    }
    let unlink_error = if create_new {
        context.publication_observed(output, PublicationOutcome::Published)?;
        match std::fs::remove_file(&temporary) {
            Ok(()) => {
                context.temporary_published(&temporary)?;
                None
            }
            Err(error) => Some(error),
        }
    } else {
        context.temporary_published(&temporary)?;
        context.publication_observed(output, PublicationOutcome::Published)?;
        None
    };
    context.publication_durability_started(output)?;
    let parent = output.parent().ok_or(JobError::State)?;
    match File::open(parent).and_then(|directory| directory.sync_all()) {
        Ok(()) => context.publication_durability_observed(output, PublicationDurability::Synced)?,
        Err(error) => {
            context.publication_durability_observed(
                output,
                PublicationDurability::Failed(error.to_string()),
            )?;
            return Err(error.into());
        }
    }
    if let Some(error) = unlink_error {
        return Err(error.into());
    }
    Ok(WavArtifact { digest, bytes })
}

/// Write an already captured stereo preview to a caller-owned unpublished sink.
/// Does not open, replace or publish files.
pub fn write_preview<W: Write + Seek>(
    sink: W,
    rate: perty_core::DeviceSampleRate,
    frames: &[[f32; 2]],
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
    for &value in frames.as_flattened() {
        if !value.is_finite() {
            return Err(sink_error("Non-finite preview"));
        }
        writer.write_sample(value).map_err(sink_error)?;
    }
    writer.finalize().map_err(sink_error)
}
