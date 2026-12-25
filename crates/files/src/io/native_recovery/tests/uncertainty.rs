//! Unconfirmed archive and head replacements.
use super::*;

#[test]
fn failed_archive_sync_cannot_advance_the_selected_head() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = store(&dir);
    let claim = store
        .new_line(RecoveryLineSeed::generate().unwrap())
        .unwrap();
    let a = publish(&store, &claim, &store.observe(&claim).unwrap());
    store.sync_directory = |stage, file| {
        if stage == RecoveryWrite::Archive {
            Err(io::Error::other("injected archive sync"))
        } else {
            file.sync_all()
        }
    };
    let (candidate, assets) = fixture::fixture();
    let document = candidate.validate(&assets).unwrap();
    assert!(matches!(
        store.publish(&claim, &a, &document, &assets, Association::Untitled {}),
        Err(RecoveryError::Durability(_))
    ));
    assert_eq!(store.observe(&claim).unwrap(), a);
    assert!(store.load(&claim, &a).is_ok());
    assert_eq!(archive_count(&store, &claim), 2);
    // Collection itself must freshly synchronize the selected archive. A read
    // after the failed capture does not permit deleting either closure.
    assert!(store.collect(&claim, &a).is_err());
    assert_eq!(archive_count(&store, &claim), 3);
}
#[test]
fn uncertain_head_reports_both_cuts_and_restart_collection_republishes() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = store(&dir);
    let claim = store
        .new_line(RecoveryLineSeed::generate().unwrap())
        .unwrap();
    let a = publish(&store, &claim, &store.observe(&claim).unwrap());
    store.sync_directory = |stage, file| {
        if stage == RecoveryWrite::Head {
            Err(io::Error::other("injected head sync"))
        } else {
            file.sync_all()
        }
    };
    let (candidate, assets) = fixture::fixture();
    let document = candidate.validate(&assets).unwrap();
    let Err(RecoveryError::UncertainHead { uncertainty, .. }) =
        store.publish(&claim, &a, &document, &assets, Association::Untitled {})
    else {
        panic!("uncertain replacement expected");
    };
    assert_eq!(uncertainty.previous.as_ref(), Some(&a));
    assert_eq!(store.observe(&claim).unwrap(), uncertainty.attempted);
    assert_eq!(archive_count(&store, &claim), 2);
    assert!(matches!(
        store.retire(&claim, &a),
        Err(RecoveryError::StaleCapability)
    ));
    let line = claim.line;
    drop(claim);
    drop(store);
    let mut reopened = RecoveryStore::open(dir.path().into(), ArchiveLimits::DEFAULT).unwrap();
    assert_eq!(
        reopened
            .lines()
            .unwrap()
            .map(Result::unwrap)
            .collect::<Vec<_>>(),
        vec![line]
    );
    let (claim, selected) = reopened.claim(line).unwrap();
    assert_eq!(selected, uncertainty.attempted);
    reopened.sync_directory = |stage, file| {
        if stage == RecoveryWrite::Head {
            Err(io::Error::other("injected restarted collection sync"))
        } else {
            file.sync_all()
        }
    };
    assert!(matches!(
        reopened.collect(&claim, &selected),
        Err(CollectionFailure::Unconfirmed(
            RecoveryError::UncertainHead { .. }
        ))
    ));
    assert_eq!(archive_count(&reopened, &claim), 3);
    reopened.sync_directory = |_, file| file.sync_all();
    let current = reopened.observe(&claim).unwrap();
    let confirmed = reopened.collect(&claim, &current).unwrap();
    assert_eq!(archive_count(&reopened, &claim), 1);
    assert!(reopened.load(&claim, &confirmed).is_ok());
}

#[test]
fn uncertain_discard_is_not_success_until_a_fresh_retirement_syncs() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = store(&dir);
    let claim = store
        .new_line(RecoveryLineSeed::generate().unwrap())
        .unwrap();
    let live = publish(&store, &claim, &store.observe(&claim).unwrap());
    store.sync_directory = |stage, file| {
        if stage == RecoveryWrite::Head {
            Err(io::Error::other("injected retirement sync"))
        } else {
            file.sync_all()
        }
    };
    let Err(RecoveryError::UncertainHead { uncertainty, .. }) = store.retire(&claim, &live) else {
        panic!("uncertain retirement");
    };
    assert!(matches!(
        store.observe(&claim).unwrap().0.body,
        HeadState::Retired {}
    ));
    // Seeing that attempted retired record cannot count as a successful discard.
    let Err(RecoveryError::UncertainHead {
        uncertainty: retried,
        ..
    }) = store.retire_uncertain(&claim, &uncertainty)
    else {
        panic!("retry must synchronize freshly");
    };
    assert_eq!(archive_count(&store, &claim), 1);
    assert!(retried.attempted.0.order > uncertainty.attempted.0.order);
    store.sync_directory = |_, file| file.sync_all();
    let retired = store.retire_uncertain(&claim, &retried).unwrap();
    assert_eq!(archive_count(&store, &claim), 1);
    let _confirmed = store.collect(&claim, &retired).unwrap();
    assert_eq!(archive_count(&store, &claim), 0);
}

#[test]
fn uncertain_inspection_never_resurrects_an_unselected_capture() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = store(&dir);
    let claim = store
        .new_line(RecoveryLineSeed::generate().unwrap())
        .unwrap();
    let live = publish(&store, &claim, &store.observe(&claim).unwrap());
    store.sync_directory = |_, _| Err(io::Error::other("injected retirement sync"));
    let Err(RecoveryError::UncertainHead { uncertainty, .. }) = store.retire(&claim, &live) else {
        panic!("uncertain retirement");
    };
    let head_path = store.line_path(claim.line).join("head.json");
    let retired_bytes = fs::read(&head_path).unwrap();
    assert!(matches!(
        store.load_uncertain(&claim, &uncertainty),
        Err(RecoveryError::NoCapture)
    ));
    assert_eq!(fs::read(&head_path).unwrap(), retired_bytes);
    assert_eq!(archive_count(&store, &claim), 1);

    // Model the other allowed crash cut. Reading it preserves the full union;
    // no saved-file witness or durable retirement follows from this observation.
    fs::write(&head_path, serde_json::to_vec(&live.0).unwrap()).unwrap();
    assert!(matches!(
        store.load_uncertain(&claim, &uncertainty).unwrap(),
        DecodedArchive::Native { publication, .. }
            if matches!(live.0.body, HeadState::Live { capture, .. } if publication == capture)
    ));
    assert_eq!(store.observe(&claim).unwrap(), live);

    let mut foreign = live.0.clone();
    foreign.order = uncertainty.attempted.0.order.next().unwrap();
    fs::write(&head_path, serde_json::to_vec(&foreign).unwrap()).unwrap();
    assert!(matches!(
        store.load_uncertain(&claim, &uncertainty),
        Err(RecoveryError::StaleCapability)
    ));
    assert_eq!(archive_count(&store, &claim), 1);
}

#[test]
fn uncertain_autosave_requires_its_exact_union_and_advances_both_orders() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = store(&dir);
    let claim = store
        .new_line(RecoveryLineSeed::generate().unwrap())
        .unwrap();
    assert_eq!(claim.id(), claim.line);
    let first = publish(&store, &claim, &store.observe(&claim).unwrap());
    assert!(first.is_live());
    store.sync_directory = |stage, file| {
        if stage == RecoveryWrite::Head {
            Err(io::Error::other("injected head sync"))
        } else {
            file.sync_all()
        }
    };
    let (candidate, assets) = fixture::fixture();
    let document = candidate.validate(&assets).unwrap();
    let Err(RecoveryError::UncertainHead { uncertainty, .. }) =
        store.publish(&claim, &first, &document, &assets, Association::Untitled {})
    else {
        panic!("uncertain publication");
    };
    let head_path = store.line_path(claim.line).join("head.json");
    let selected = fs::read(&head_path).unwrap();
    let mut foreign = uncertainty.attempted.0.clone();
    foreign.order = foreign.order.next().unwrap();
    fs::write(&head_path, serde_json::to_vec(&foreign).unwrap()).unwrap();
    let before = archive_count(&store, &claim);
    assert!(matches!(
        store.publish_uncertain(
            &claim,
            &uncertainty,
            &document,
            &assets,
            Association::Untitled {}
        ),
        Err(RecoveryError::StaleCapability)
    ));
    assert_eq!(archive_count(&store, &claim), before);
    fs::write(&head_path, selected).unwrap();
    store.sync_directory = |_, file| file.sync_all();
    let published = store
        .publish_uncertain(
            &claim,
            &uncertainty,
            &document,
            &assets,
            Association::Untitled {},
        )
        .unwrap();
    assert!(published.0.order > uncertainty.attempted.0.order);
    assert!(store.load(&claim, &published).is_ok());
}
