//! Deterministic inputs for the requested-allocation history experiment.
#[path = "note_rack_fixture.rs"]
mod canonical_fixture;

use perty_core::{midi::MidiNote, units::DeviceSampleRate};
use perty_project::{
    assets::{CanonicalAsset, PcmShape, SourceChannelCount, SourceFrameCount, SourceSampleRate},
    authoring::{
        AllocationAuthority,
        operations::*,
        revision::{OpenInstanceCount, OpenInstanceRegistry},
    },
    identity::{NoteId, SampleId},
    sampling::{SampleAsset, SampleDefaults, SampleOrigin, SampleSource, SamplingData},
};
use std::num::NonZeroUsize;

#[derive(Debug, Clone, Copy)]
#[must_use]
pub struct FixtureNoteCount(NonZeroUsize);
impl FixtureNoteCount {
    pub fn new(value: usize) -> Self {
        Self(NonZeroUsize::new(value).unwrap())
    }
    pub const fn get(self) -> usize {
        self.0.get()
    }
}

pub fn pcm(frames: SourceFrameCount) -> CanonicalAsset {
    CanonicalAsset::from_pcm(
        PcmShape::new(
            SourceSampleRate::try_from(DeviceSampleRate::CD_QUALITY).unwrap(),
            SourceChannelCount::try_from(1).unwrap(),
            frames,
        ),
        &vec![0.25; usize::try_from(frames.as_u64()).unwrap()],
    )
    .unwrap()
}
fn metadata() -> SampleImportMetadata {
    SampleImportMetadata {
        name: "Retention PCM".into(),
        description: String::new(),
        defaults: SampleDefaults::new(None, None, None).unwrap(),
        source: SampleSource::new(SampleOrigin::Imported { path_hint: None }, None),
    }
}
pub fn open(notes: FixtureNoteCount, frames: Option<SourceFrameCount>) -> ApplicationCore {
    let (mut candidate, mut assets) = canonical_fixture::fixture();
    let authority = AllocationAuthority::open(candidate.allocation.clone());
    let mut batch = authority.begin();
    let template = candidate.patterns[0].notes[0].clone();
    for _ in 1..notes.get() {
        let mut note = template.clone();
        note.id = batch.allocate::<NoteId>().unwrap();
        candidate.patterns[0].note_order.push(note.id);
        candidate.patterns[0].notes.push(note);
    }
    if let Some(frames) = frames {
        let id = batch.allocate::<SampleId>().unwrap();
        let pcm = pcm(frames);
        let metadata = metadata();
        candidate.sampling = SamplingData::new(
            vec![SampleAsset::new(
                id,
                metadata.name,
                metadata.description,
                pcm.id(),
                metadata.defaults,
                metadata.source,
            )],
            vec![],
        )
        .unwrap();
        assets = assets.admit_batch([pcm]).unwrap();
    }
    candidate.allocation = batch.candidate_snapshot(&authority).unwrap();
    let owner = OpenInstanceRegistry::new(OpenInstanceCount::new(1))
        .open_with(candidate, assets, |bytes| {
            bytes.fill(71);
            Ok(())
        })
        .unwrap();
    ApplicationCore::new(
        owner,
        ApplicationLimits {
            operations: OperationCount::new(8),
            document_bytes: DocumentByteCount::new(16 * 1024 * 1024),
            history_units: HistoryUnitCount::new(64),
            history_bytes: perty_project::authoring::operations::HistoryByteCount::new(1 << 30),
            restoration_bytes: perty_project::authoring::operations::HistoryByteCount::new(1 << 30),
            retained_asset_bytes: RetainedAssetByteCount::new(32 * 1024 * 1024),
            preparation_bytes: PreparationByteCount::new(128 * 1024 * 1024),
        },
    )
    .unwrap()
}
/// The first note of the pattern at another pitch.
fn replace_pitch(
    pattern: &perty_project::patterns::Pattern,
    pitch: perty_core::midi::MidiNote,
) -> perty_project::authoring::operations::ProjectOperation {
    let id = pattern.note_order[0];
    let note = pattern.notes.iter().find(|note| note.id == id).unwrap();
    let mut draft = perty_project::authoring::operations::NoteDraft::from(note);
    draft.pitch = pitch;
    perty_project::authoring::operations::ProjectOperation::Musical(
        perty_project::authoring::operations::MusicalEdit::ReplaceNote {
            pattern: perty_project::authoring::operations::PatternTarget::Existing(pattern.id),
            note: id,
            draft,
        },
    )
}

pub fn pitch(core: &mut ApplicationCore, pitch: MidiNote) {
    let snapshot = core.snapshot();
    let pattern = &snapshot.document().data().patterns[0];
    let result = core
        .execute(
            snapshot.revision().expected(),
            AtomicEdit::single(replace_pitch(pattern, pitch)),
        )
        .unwrap();
    assert_eq!(result.effect(), OperationEffect::Complete);
}
pub fn travel(core: &mut ApplicationCore, direction: HistoryDirection, steps: HistoryUnitCount) {
    for _ in 0..steps.get() {
        let prepared = core
            .prepare_history(core.snapshot().revision().expected(), direction)
            .unwrap();
        let OperationReservation::Ready(reserved) = core.reserve(prepared) else {
            panic!("history restoration refused");
        };
        assert_eq!(reserved.publish().effect(), OperationEffect::Complete);
    }
}
pub fn import(core: &mut ApplicationCore, frames: SourceFrameCount) {
    let import = PcmSampleImport::new(pcm(frames), None, metadata(), None).unwrap();
    let result = core
        .execute(
            core.snapshot().revision().expected(),
            AtomicEdit::single(ProjectOperation::ImportPcmSample(import)),
        )
        .unwrap();
    assert_eq!(result.effect(), OperationEffect::Complete);
}
