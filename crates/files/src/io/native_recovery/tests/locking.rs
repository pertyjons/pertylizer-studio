//! Cache and line locks, replaced coordination and opened handles.
use super::*;

#[test]
fn independent_live_lines_and_cache_operations_never_wait() {
    let dir = tempfile::tempdir().unwrap();
    let first = store(&dir);
    let second = store(&dir);
    let a = first
        .new_line(RecoveryLineSeed::generate().unwrap())
        .unwrap();
    let b = second
        .new_line(RecoveryLineSeed::generate().unwrap())
        .unwrap();
    assert_ne!(a.line, b.line);
    assert!(matches!(second.claim(a.line), Err(RecoveryError::Busy)));
    let operation = first.operation().unwrap();
    assert!(matches!(
        second.new_line(RecoveryLineSeed::generate().unwrap()),
        Err(RecoveryError::Busy)
    ));
    drop(operation);
    let id = a.line;
    drop(a);
    let (_claim, head) = second.claim(id).unwrap();
    assert!(matches!(head.0.body, HeadState::Retired {}));
}

#[test]
fn pre_minted_line_identity_is_never_reallocated_or_adopted_after_partial_failure() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = store(&dir);
    let seed = RecoveryLineSeed::generate().unwrap();
    store.sync_directory = |_, _| Err(io::Error::other("injected initial head sync"));
    assert!(matches!(
        store.new_line(seed),
        Err(RecoveryError::UncertainHead { .. })
    ));
    let line_path = dir.path().join(seed.to_string());
    let head = fs::read(line_path.join("head.json")).unwrap();
    let entries = fs::read_dir(dir.path()).unwrap().count();
    store.sync_directory = |_, file| file.sync_all();
    assert!(
        matches!(store.new_line(seed), Err(RecoveryError::Io(error)) if error.kind() == io::ErrorKind::AlreadyExists)
    );
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), entries);
    assert_eq!(fs::read(line_path.join("head.json")).unwrap(), head);
    let new_seed = RecoveryLineSeed::generate().unwrap();
    let claim = store.new_line(new_seed).unwrap();
    assert_ne!(claim.id().to_string(), seed.to_string());
}
#[test]
fn replaced_coordination_file_refuses_old_capabilities() {
    let dir = tempfile::tempdir().unwrap();
    let store = store(&dir);
    let claim = store
        .new_line(RecoveryLineSeed::generate().unwrap())
        .unwrap();
    let observed = store.observe(&claim).unwrap();
    fs::rename(
        dir.path().join("coordination.lock"),
        dir.path().join("old.lock"),
    )
    .unwrap();
    let _replacement = RecoveryStore::open(dir.path().into(), ArchiveLimits::DEFAULT).unwrap();
    assert!(matches!(
        store.retire(&claim, &observed),
        Err(RecoveryError::StaleCapability)
    ));
}
#[test]
fn cache_and_line_locks_exclude_another_process_and_release_on_exit() {
    const CHILD_PATH: &str = "PERTYLIZER_RECOVERY_LOCK_TEST_PATH";
    if let Some(path) = std::env::var_os(CHILD_PATH) {
        let root = PathBuf::from(path);
        let error = RecoveryStore::open(root.clone(), ArchiveLimits::DEFAULT);
        if std::env::var_os("PERTYLIZER_RECOVERY_OPERATION_LOCK").is_some() {
            assert!(matches!(error, Err(RecoveryError::Busy)));
        } else {
            let store = error.unwrap();
            let line = store.lines().unwrap().next().unwrap().unwrap();
            assert!(matches!(store.claim(line), Err(RecoveryError::Busy)));
        }
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let store = store(&dir);
    let claim = store
        .new_line(RecoveryLineSeed::generate().unwrap())
        .unwrap();
    let run_child = |operation: bool| {
        let mut command = std::process::Command::new(std::env::current_exe().unwrap());
        command.args(["--exact", "io::native_recovery::tests::locking::cache_and_line_locks_exclude_another_process_and_release_on_exit", "--nocapture"])
            .env(CHILD_PATH, dir.path());
        if operation {
            command.env("PERTYLIZER_RECOVERY_OPERATION_LOCK", "1");
        }
        let output = command.output().unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stdout)
        );
    };
    run_child(false);
    let operation = store.operation().unwrap();
    run_child(true);
    drop(operation);
    let line = claim.line;
    drop(claim);
    assert!(store.claim(line).is_ok());
}

#[test]
#[cfg(target_os = "linux")]
fn opened_handle_rejects_fifo_and_symlink_even_without_the_precheck() {
    assert_eq!(
        NONBLOCK_NOFOLLOW,
        i32::try_from((rustix::fs::OFlags::NONBLOCK | rustix::fs::OFlags::NOFOLLOW).bits())
            .unwrap()
    );
    let dir = tempfile::tempdir().unwrap();
    let fifo = dir.path().join("fifo");
    rustix::fs::mkfifoat(
        rustix::fs::CWD,
        &fifo,
        rustix::fs::Mode::RUSR | rustix::fs::Mode::WUSR,
    )
    .unwrap();
    // Bypass the preliminary metadata check to exercise a FIFO installed in
    // that race window. O_NONBLOCK must permit immediate handle validation.
    assert!(matches!(
        open_regular_handle(&fifo, false),
        Err(RecoveryError::NonRegular(_))
    ));
    let file = dir.path().join("file");
    fs::write(&file, b"regular").unwrap();
    let link = dir.path().join("link");
    std::os::unix::fs::symlink(&file, &link).unwrap();
    assert!(open_regular_handle(&link, false).is_err());
    assert!(open_regular_handle(&file, false).is_ok());
}

#[test]
fn original_handle_namespace_is_checked_after_a_parent_alias_changes() {
    let dir = tempfile::tempdir().unwrap();
    let cache = dir.path().join("cache");
    let outside = dir.path().join("outside");
    fs::create_dir(&cache).unwrap();
    fs::create_dir(&outside).unwrap();
    fs::write(cache.join("original"), b"cache payload must not be decoded").unwrap();
    fs::write(outside.join("original"), b"manual").unwrap();
    let alias = dir.path().join("parent");
    std::os::unix::fs::symlink(&outside, &alias).unwrap();
    let root = NativeRecoveryRoot::new(cache.clone()).unwrap();
    let requested = alias.join("original");
    root.admit(&requested).unwrap();
    fs::remove_file(&alias).unwrap();
    std::os::unix::fs::symlink(&cache, &alias).unwrap();
    let opened = open_regular(&requested, false).unwrap();
    assert!(matches!(
        inspect_original_handle(&opened, &root).unwrap(),
        Some(Detachment::ReservedPath)
    ));
}

#[test]
fn concurrent_cache_creation_never_exposes_uninitialized_coordination_metadata() {
    let dir = tempfile::tempdir().unwrap();
    let barrier = std::sync::Arc::new(std::sync::Barrier::new(8));
    std::thread::scope(|scope| {
        let mut workers = Vec::new();
        for _ in 0..8 {
            let barrier = std::sync::Arc::clone(&barrier);
            let root = dir.path();
            workers.push(scope.spawn(move || {
                barrier.wait();
                match RecoveryStore::open(root.into(), ArchiveLimits::DEFAULT) {
                    Ok(store) => Some(store.generation),
                    Err(RecoveryError::Busy) => None,
                    Err(error) => {
                        panic!("initialization must not publish incomplete JSON: {error}")
                    }
                }
            }));
        }
        let generations: Vec<_> = workers
            .into_iter()
            .filter_map(|worker| worker.join().unwrap())
            .collect();
        assert!(!generations.is_empty());
        let reopened = store(&dir);
        assert!(
            generations
                .iter()
                .all(|generation| *generation == reopened.generation)
        );
    });
    let entries: Vec<_> = fs::read_dir(dir.path())
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(entries, vec![std::ffi::OsString::from("coordination.lock")]);
}
