mod export;
mod render;

use super::*;
use sha2::{Digest, Sha256};
use std::sync::{Condvar, Mutex};
struct RenderProbeState {
    reached: bool,
    released: bool,
}
static RENDER_PROBE: (Mutex<RenderProbeState>, Condvar) = (
    Mutex::new(RenderProbeState {
        reached: false,
        released: false,
    }),
    Condvar::new(),
);
pub(super) fn pause_after_first_block() {
    let (lock, changed) = &RENDER_PROBE;
    let mut state = lock.lock().unwrap();
    state.reached = true;
    changed.notify_all();
    while !state.released {
        state = changed.wait(state).unwrap();
    }
}
struct ReleaseRenderProbe;
impl Drop for ReleaseRenderProbe {
    fn drop(&mut self) {
        let (lock, changed) = &RENDER_PROBE;
        let mut state = lock.lock().unwrap_or_else(|error| error.into_inner());
        state.released = true;
        changed.notify_all();
    }
}
use crate::tests::owned_patch_cases::{fixture, limits, profile};
use perty_core::DeviceSampleRate;
use perty_engine::host::session::{SessionCommandCapacity, SessionLimits};
use perty_project::{
    assets::{SourceChannelCount, SourceFrameCount, SourceSampleRate},
    authoring::{
        operations::*,
        revision::{OpenInstanceCount, OpenInstanceRegistry},
    },
};
use std::time::{Duration, Instant};
/// A folder for the exported file, removed at the end.
struct Output(std::path::PathBuf);
impl Output {
    fn new() -> Self {
        let mut token = [0_u8; 16];
        getrandom::fill(&mut token).unwrap();
        let directory = std::env::temp_dir().join(format!(
            "pertylizer-native-wav-{:032x}",
            u128::from_le_bytes(token)
        ));
        std::fs::create_dir(&directory).unwrap();
        Self(directory)
    }
    fn wav(&self) -> std::path::PathBuf {
        self.0.join("render.wav")
    }
    fn is_empty(&self) -> bool {
        std::fs::read_dir(&self.0).unwrap().next().is_none()
    }
}
impl Drop for Output {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
fn samples(path: &std::path::Path) -> Vec<f32> {
    hound::WavReader::open(path)
        .unwrap()
        .samples::<f32>()
        .collect::<std::result::Result<_, _>>()
        .unwrap()
}

fn service() -> ApplicationService<()> {
    let (data, assets) = fixture();
    service_from_candidate(data, assets)
}
fn service_from_candidate(
    data: perty_project::document::ProjectCandidate,
    assets: perty_project::assets::CanonicalAssets,
) -> ApplicationService<()> {
    let owner = OpenInstanceRegistry::new(OpenInstanceCount::new(1))
        .open(data, assets)
        .unwrap();
    ApplicationService::new(
        ApplicationCore::new(
            owner,
            ApplicationLimits {
                operations: OperationCount::new(8),
                document_bytes: DocumentByteCount::new(1_000_000),
                history_units: HistoryUnitCount::new(16),
                history_bytes: perty_project::authoring::operations::HistoryByteCount::new(1 << 30),
                restoration_bytes: perty_project::authoring::operations::HistoryByteCount::new(
                    1 << 30,
                ),
                retained_asset_bytes: RetainedAssetByteCount::new(1_000_000),
                preparation_bytes: PreparationByteCount::new(4_000_000),
            },
        )
        .unwrap(),
    )
}
fn registry() -> NativeJobs {
    NativeJobs::new(
        JobLimits {
            records: JobCount::new(4),
            queued: JobCount::new(4),
            workers: JobCount::new(1),
            captured_bytes: JobBytes::new(4_000_000),
            result_bytes: JobBytes::new(4_000_000),
            items_per_job: WorkCount::new(1),
            frames_per_job: WorkCount::new(32768),
            artifacts_per_job: JobCount::new(1),
            path_bytes: JobBytes::new(4096),
        },
        &[],
    )
    .unwrap()
}
fn options() -> NativeJobRequest {
    NativeJobRequest {
        shape: PcmShape::new(
            SourceSampleRate::try_from(DeviceSampleRate::new(44_100).unwrap()).unwrap(),
            SourceChannelCount::try_from(2).unwrap(),
            SourceFrameCount::try_from(8192).unwrap(),
        ),
        source_stop: SongTick::new(1000),
        host: NativeHostSettings {
            maximum_block_size: FrameCount::new(256),
            selection: SelectionLimits::new(
                SamplerZoneCount::measured(64),
                SamplerSelectionWork::measured(100_000_000),
                PreparedBytes::measured(1_000_000),
                PreparedBytes::measured(8_000_000),
            )
            .unwrap(),
        },
        limits: limits(),
        mix: MixPolicy::FloatHeadroom,
        transfers: SessionTransferLimits {
            session: SessionLimits {
                commands: SessionCommandCapacity::new(4).unwrap(),
                command_bytes: PreparedBytes::limit(64_000).unwrap(),
            },
            control_bytes: PreparedBytes::limit(1_000_000).unwrap(),
        },
        qualifications: ResultQualificationCount::new(256),
        probe: NativeJobProbe::None,
    }
}
fn finish(jobs: &mut NativeJobs, id: JobId) -> JobObservation {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        jobs.poll().unwrap();
        let observation = jobs.status(id).unwrap();
        if observation.state.is_terminal() && observation.joined {
            return observation;
        }
        assert!(Instant::now() < deadline, "native audio job did not finish");
        std::thread::sleep(Duration::from_millis(1));
    }
}
fn silence(service: &mut ApplicationService<()>) {
    let snapshot = service.read().snapshot().clone();
    let edits = snapshot
        .document()
        .data()
        .patterns
        .iter()
        .flat_map(|pattern| {
            pattern.notes.iter().map(|note| {
                ProjectOperation::Delete(DeleteEntity::Note {
                    pattern: pattern.id,
                    note: note.id,
                })
            })
        })
        .collect();
    let result = service
        .execute(snapshot.revision().expected(), AtomicEdit::new(edits))
        .unwrap();
    assert_eq!(result.operation().effect(), OperationEffect::Complete);
}
