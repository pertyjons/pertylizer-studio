use super::*;
use crate::native_test_support::sample_fixture as fixture;
use std::io::Write;

mod association;
mod collection;
mod discovery;
mod locking;
mod metadata;
mod process_exit;
mod uncertainty;

fn store(dir: &tempfile::TempDir) -> RecoveryStore {
    RecoveryStore::open(dir.path().into(), ArchiveLimits::DEFAULT).unwrap()
}
fn publish(store: &RecoveryStore, claim: &LineClaim, observed: &ObservedHead) -> ObservedHead {
    let (candidate, assets) = fixture::fixture();
    let document = candidate.validate(&assets).unwrap();
    store
        .publish(
            claim,
            observed,
            &document,
            &assets,
            Association::Untitled {},
        )
        .unwrap()
}

fn archive_count(store: &RecoveryStore, claim: &LineClaim) -> usize {
    fs::read_dir(store.line_path(claim.line))
        .unwrap()
        .map(Result::unwrap)
        .filter(|entry| entry.path().extension().is_some_and(|ext| ext == "zip"))
        .count()
}
