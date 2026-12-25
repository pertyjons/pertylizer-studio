use super::*;

#[test]
fn missing_root_case_variants_reserve_descendants_without_creating_storage() {
    let dir = tempfile::tempdir().unwrap();
    let cache = dir.path().join("native-recovery");
    let root = NativeRecoveryRoot::new(cache.clone()).unwrap();
    for name in ["native-recovery", "NATIVE-RECOVERY"] {
        let destination = dir.path().join(name).join("capture.ptz.zip");
        assert!(matches!(
            root.admit(&destination),
            Err(RecoveryRootError::Reserved(_))
        ));
    }
    root.admit(&dir.path().join("ordinary.ptz.zip")).unwrap();
    assert!(!cache.exists());
    assert!(!dir.path().join("NATIVE-RECOVERY").exists());
}

#[test]
fn existing_root_uses_identity_for_case_variants() {
    let dir = tempfile::tempdir().unwrap();
    let cache = dir.path().join("native-recovery");
    let variant = dir.path().join("NATIVE-RECOVERY");
    let other = dir.path().join("other");
    fs::create_dir(&cache).unwrap();
    fs::create_dir(&other).unwrap();
    assert!(same_existing_identity(&cache, &cache).unwrap());
    assert!(!same_existing_identity(&cache, &other).unwrap());
    let root = NativeRecoveryRoot::new(cache.clone()).unwrap();
    if variant.exists() {
        assert!(same_existing_identity(&cache, &variant).unwrap());
        assert!(matches!(
            root.admit(&variant.join("capture.ptz.zip")),
            Err(RecoveryRootError::Reserved(_))
        ));
    } else {
        fs::create_dir(&variant).unwrap();
        assert!(!same_existing_identity(&cache, &variant).unwrap());
        root.admit(&variant.join("capture.ptz.zip")).unwrap();
    }
}

#[test]
#[cfg(unix)]
fn existing_alias_prefix_is_compared_by_identity_before_missing_children() {
    let dir = tempfile::tempdir().unwrap();
    let cache = dir.path().join("cache");
    let alias = dir.path().join("alias");
    fs::create_dir(&cache).unwrap();
    std::os::unix::fs::symlink(&cache, &alias).unwrap();
    assert!(same_existing_identity(&cache, &alias).unwrap());
    assert!(possible_prefix(&cache, &alias.join("capture.ptz.zip")).unwrap());
    assert!(possible_prefix(&alias, &cache.join("capture.ptz.zip")).unwrap());
}
