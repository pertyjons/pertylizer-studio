//! Original-file associations and detachment.
use super::*;

#[test]
fn repeated_semantic_state_with_a_new_manual_publication_detaches_old_recovery() {
    let cache = tempfile::tempdir().unwrap();
    let originals = tempfile::tempdir().unwrap();
    let source = originals.path().join("manual.ptz.zip");
    let store = store(&cache);
    let claim = store
        .new_line(RecoveryLineSeed::generate().unwrap())
        .unwrap();
    let initial = store.observe(&claim).unwrap();
    let (candidate, assets) = fixture::fixture();
    let document = candidate.validate(&assets).unwrap();
    let base = PublicationId::generate().unwrap();
    let write_manual = |publication| {
        durable(
            atomic::write_durable_with(&source, |file| {
                archive::encode(
                    file,
                    &document,
                    &assets,
                    publication,
                    ArchiveLimits::DEFAULT,
                )
                .map_err(RecoveryError::from)
            })
            .unwrap(),
        )
        .unwrap();
    };
    write_manual(base);
    let head = store
        .publish(
            &claim,
            &initial,
            &document,
            &assets,
            Association::Saved {
                original: source.clone(),
                base,
            },
        )
        .unwrap();
    assert!(
        matches!(store.inspect_original(&claim, &head).unwrap(), Eligibility::MatchingManual { original, publication } if original == source && publication == base)
    );
    // An answered-later offer must recheck: identical authored A with a new
    // manual witness cannot leave this old head eligible as edits after new A.
    write_manual(PublicationId::generate().unwrap());
    assert!(matches!(
        store.inspect_original(&claim, &head).unwrap(),
        Eligibility::Detached(Detachment::DifferentPublication)
    ));
    assert!(store.load(&claim, &head).is_ok());
    fs::remove_file(&source).unwrap();
    assert!(matches!(
        store.inspect_original(&claim, &head).unwrap(),
        Eligibility::Detached(Detachment::Unreadable(_))
    ));
}
#[test]
fn cache_archive_paths_cannot_become_manual_associations() {
    let cache = tempfile::tempdir().unwrap();
    let store = store(&cache);
    let first = store
        .new_line(RecoveryLineSeed::generate().unwrap())
        .unwrap();
    let first_head = publish(&store, &first, &store.observe(&first).unwrap());
    assert!(matches!(
        store.inspect_original(&first, &first_head).unwrap(),
        Eligibility::Untitled
    ));
    let HeadState::Live {
        capture, location, ..
    } = first_head.0.body
    else {
        panic!("capture");
    };
    let second = store
        .new_line(RecoveryLineSeed::generate().unwrap())
        .unwrap();
    let initial = store.observe(&second).unwrap();
    let (candidate, assets) = fixture::fixture();
    let document = candidate.validate(&assets).unwrap();
    let foreign = store
        .publish(
            &second,
            &initial,
            &document,
            &assets,
            Association::Saved {
                original: RecoveryStore::archive_path(&store.line_path(first.line), location),
                base: capture,
            },
        )
        .unwrap();
    assert!(matches!(
        store.inspect_original(&second, &foreign).unwrap(),
        Eligibility::Detached(Detachment::ReservedPath)
    ));
    let outside = tempfile::tempdir().unwrap();
    let alias = outside.path().join("manual-alias.ptz.zip");
    fs::hard_link(
        RecoveryStore::archive_path(&store.line_path(first.line), location),
        &alias,
    )
    .unwrap();
    let aliased = store
        .publish(
            &second,
            &foreign,
            &document,
            &assets,
            Association::Saved {
                original: alias,
                base: capture,
            },
        )
        .unwrap();
    assert!(matches!(
        store.inspect_original(&second, &aliased).unwrap(),
        Eligibility::Detached(Detachment::AliasedOriginal)
    ));
}
