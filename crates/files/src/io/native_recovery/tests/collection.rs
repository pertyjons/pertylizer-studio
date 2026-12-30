//! Collection authority and cleanup failures.
use super::*;

#[test]
fn exact_head_fences_stale_cleanup_and_restart_retains_pcm() {
    let dir = tempfile::tempdir().unwrap();
    let store = store(&dir);
    let claim = store
        .new_line(RecoveryLineSeed::generate().unwrap())
        .unwrap();
    let initial = store.observe(&claim).unwrap();
    let a = publish(&store, &claim, &initial);
    let b = publish(&store, &claim, &a);
    assert_ne!(a, b);
    assert!(matches!(
        store.retire(&claim, &a),
        Err(RecoveryError::StaleCapability)
    ));
    let line = claim.line;
    drop(claim);
    drop(store);
    let reopened = RecoveryStore::open(dir.path().into(), ArchiveLimits::DEFAULT).unwrap();
    let (claim, observed) = reopened.claim(line).unwrap();
    assert_eq!(observed, b);
    let DecodedArchive::Native {
        document, assets, ..
    } = reopened.load(&claim, &observed).unwrap()
    else {
        panic!("native capture");
    };
    let (candidate, expected_assets) = fixture::fixture();
    assert_eq!(*document, candidate.validate(&expected_assets).unwrap());
    for asset in expected_assets.iter() {
        assert_eq!(
            assets.get(asset.id(), asset.encoding()).unwrap().bytes(),
            asset.bytes()
        );
    }
    reopened.collect(&claim, &observed).unwrap();
    assert!(reopened.load(&claim, &observed).is_ok());
    let retired = reopened.retire(&claim, &observed).unwrap();
    reopened.collect(&claim, &retired).unwrap();
    assert_eq!(fs::read_dir(reopened.line_path(line)).unwrap().count(), 2);
}
#[test]
fn missing_or_corrupt_heads_never_authorize_collection() {
    for corrupt in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let store = store(&dir);
        let claim = store
            .new_line(RecoveryLineSeed::generate().unwrap())
            .unwrap();
        let initial = store.observe(&claim).unwrap();
        let live = publish(&store, &claim, &initial);
        let path = store.line_path(claim.line);
        if corrupt {
            fs::write(path.join("head.json"), b"{}").unwrap();
        } else {
            fs::remove_file(path.join("head.json")).unwrap();
        }
        assert!(store.collect(&claim, &live).is_err());
        assert_eq!(
            fs::read_dir(&path)
                .unwrap()
                .filter_map(Result::ok)
                .filter(|entry| entry.path().extension().is_some_and(|ext| ext == "zip"))
                .count(),
            1
        );
    }
}

#[test]
fn failed_cleanup_keeps_the_new_copy_selected() {
    let dir = tempfile::tempdir().unwrap();
    let store = store(&dir);
    let claim = store
        .new_line(RecoveryLineSeed::generate().unwrap())
        .unwrap();
    let live = publish(&store, &claim, &store.observe(&claim).unwrap());
    let obstacle = RecoveryStore::archive_path(
        &store.line_path(claim.line),
        ArchiveLocation::generate().unwrap(),
    );
    fs::create_dir(&obstacle).unwrap();
    assert!(
        matches!(store.collect(&claim, &live), Err(RecoveryError::NonRegular(path)) if path == obstacle)
    );
    assert!(store.load(&claim, &live).is_ok());
    fs::remove_dir(&obstacle).unwrap();
    store.collect(&claim, &live).unwrap();
    assert!(store.load(&claim, &live).is_ok());
    assert_eq!(archive_count(&store, &claim), 1);
}

#[test]
fn a_damaged_or_missing_older_copy_never_stops_a_new_one_or_its_removal() {
    for missing in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let store = store(&dir);
        let claim = store
            .new_line(RecoveryLineSeed::generate().unwrap())
            .unwrap();
        let break_copy = |head: &ObservedHead| {
            let HeadState::Live { location, .. } = head.0.body else {
                panic!("live head");
            };
            let file = RecoveryStore::archive_path(&store.line_path(claim.line), location);
            if missing {
                fs::remove_file(file).unwrap();
            } else {
                fs::write(file, b"damaged").unwrap();
            }
        };
        let first = publish(&store, &claim, &store.observe(&claim).unwrap());
        break_copy(&first);
        let second = publish(&store, &claim, &first);
        store.collect(&claim, &second).unwrap();
        assert!(store.load(&claim, &second).is_ok());
        assert_eq!(archive_count(&store, &claim), 1);
        break_copy(&second);
        let retired = store.retire(&claim, &second).unwrap();
        store.collect(&claim, &retired).unwrap();
        assert_eq!(archive_count(&store, &claim), 0);
    }
}
