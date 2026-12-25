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
    let confirmed = reopened.collect(&claim, &observed).unwrap();
    assert_ne!(confirmed, observed);
    assert!(reopened.load(&claim, &confirmed).is_ok());
    assert!(matches!(
        reopened.retire(&claim, &observed),
        Err(RecoveryError::StaleCapability)
    ));
    let retired = reopened.retire(&claim, &confirmed).unwrap();
    let _confirmed = reopened.collect(&claim, &retired).unwrap();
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
fn cleanup_failure_returns_the_new_confirmed_head_without_observational_refresh() {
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
    let Err(CollectionFailure::Cleanup {
        confirmed,
        source: RecoveryError::NonRegular(path),
    }) = store.collect(&claim, &live)
    else {
        panic!("cleanup must retain its newly confirmed capability");
    };
    assert_eq!(path, obstacle);
    assert!(obstacle.is_dir());
    assert_ne!(*confirmed, live);
    assert!(store.load(&claim, &confirmed).is_ok());
    assert!(matches!(
        store.load(&claim, &live),
        Err(RecoveryError::StaleCapability)
    ));
    fs::remove_dir(&obstacle).unwrap();
    let final_head = store.collect(&claim, &confirmed).unwrap();
    assert!(store.load(&claim, &final_head).is_ok());
    assert_eq!(archive_count(&store, &claim), 1);
}
