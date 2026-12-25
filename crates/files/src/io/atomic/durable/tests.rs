use super::*;
use std::{
    cell::Cell,
    io::Write,
    os::unix::fs::{PermissionsExt, symlink},
};

#[derive(Debug, thiserror::Error)]
enum Failure {
    #[error(transparent)]
    Atomic(#[from] AtomicWriteError),
    #[error(transparent)]
    Io(#[from] io::Error),
    #[error("injected payload failure")]
    Injected,
}

fn no_temporaries(directory: &Path) {
    assert!(fs::read_dir(directory).unwrap().all(|entry| {
        !entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with(super::super::TEMP_PREFIX)
    }));
}

#[test]
fn completed_payload_replaces_bytes_and_syncs_the_parent_directory() {
    let directory = tempfile::tempdir().unwrap();
    let destination = directory.path().join("project.ptz.zip");
    fs::write(&destination, b"previous").unwrap();
    let outcome = write_durable_with::<_, Failure>(&destination, |file| {
        file.write_all(b"complete native container")?;
        Ok("payload receipt")
    })
    .unwrap();
    assert!(matches!(
        outcome,
        DurableWriteOutcome::Durable("payload receipt")
    ));
    assert_eq!(
        fs::read(&destination).unwrap(),
        b"complete native container"
    );
    no_temporaries(directory.path());
}

#[test]
fn directory_sync_failure_names_completed_replacement_and_preserves_payload_receipt() {
    let directory = tempfile::tempdir().unwrap();
    let destination = directory.path().join("project.ptz.zip");
    fs::write(&destination, b"previous").unwrap();
    let outcome = write_with_directory_sync::<_, Failure>(
        &destination,
        |file| {
            file.write_all(b"replacement")?;
            Ok("captured revision")
        },
        |_| {
            assert_eq!(fs::read(&destination).unwrap(), b"replacement");
            Err(io::Error::other("injected parent sync failure"))
        },
    )
    .unwrap();
    let DurableWriteOutcome::ReplacedWithoutDurability { value, error } = outcome else {
        panic!("replacement must not claim durability");
    };
    assert_eq!(value, "captured revision");
    assert_eq!(error.path, destination);
    assert_eq!(error.directory, directory.path());
    assert!(error.to_string().contains("injected parent sync failure"));
    assert!(std::error::Error::source(&error).is_some());
    no_temporaries(directory.path());
}

#[test]
fn partial_payload_failure_preserves_old_bytes_and_never_attempts_directory_sync() {
    let directory = tempfile::tempdir().unwrap();
    let destination = directory.path().join("project.ptz.zip");
    fs::write(&destination, b"previous").unwrap();
    let synced = Cell::new(false);
    let error = write_with_directory_sync::<(), Failure>(
        &destination,
        |file| {
            file.write_all(b"partial")?;
            Err(Failure::Injected)
        },
        |_| {
            synced.set(true);
            Ok(())
        },
    )
    .unwrap_err();
    assert!(matches!(error, Failure::Injected));
    assert!(!synced.get());
    assert_eq!(fs::read(&destination).unwrap(), b"previous");
    no_temporaries(directory.path());
}

#[test]
fn unavailable_parent_refuses_before_payload_invocation() {
    let directory = tempfile::tempdir().unwrap();
    let destination = directory.path().join("missing/project.ptz.zip");
    let called = Cell::new(false);
    let error = write_durable_with::<(), Failure>(&destination, |_| {
        called.set(true);
        Ok(())
    })
    .unwrap_err();
    assert!(matches!(
        error,
        Failure::Atomic(AtomicWriteError::OpenDirectory { .. })
    ));
    assert!(!called.get());
    no_temporaries(directory.path());
}

#[test]
fn directories_and_symbolic_links_refuse_without_replacing_existing_namespace_entries() {
    let directory = tempfile::tempdir().unwrap();
    let target = directory.path().join("target");
    fs::write(&target, b"target bytes").unwrap();
    for mode in 0..3 {
        let destination = directory.path().join(format!("entry-{mode}"));
        if mode == 0 {
            fs::create_dir(&destination).unwrap();
        } else {
            symlink(
                if mode == 1 {
                    target.clone()
                } else {
                    directory.path().join("absent")
                },
                &destination,
            )
            .unwrap();
        }
        let error = write_durable_with::<(), Failure>(&destination, |file| {
            file.write_all(b"replacement")?;
            Ok(())
        })
        .unwrap_err();
        assert!(matches!(
            error,
            Failure::Atomic(AtomicWriteError::Destination { .. })
        ));
        let metadata = fs::symlink_metadata(&destination).unwrap();
        assert_eq!(metadata.is_dir(), mode == 0);
        assert_eq!(metadata.file_type().is_symlink(), mode != 0);
        assert_eq!(fs::read(&target).unwrap(), b"target bytes");
        no_temporaries(directory.path());
    }
}

#[test]
fn ordinary_permission_policy_is_applied_before_durable_success() {
    let directory = tempfile::tempdir().unwrap();
    let destination = directory.path().join("private.ptz.zip");
    fs::write(&destination, b"previous").unwrap();
    fs::set_permissions(&destination, fs::Permissions::from_mode(0o640)).unwrap();
    for expected in [0o640, 0o644] {
        if expected == 0o644 {
            fs::remove_file(&destination).unwrap();
        }
        let outcome = write_durable_with::<(), Failure>(&destination, |file| {
            file.write_all(b"replacement")?;
            Ok(())
        })
        .unwrap();
        assert!(matches!(outcome, DurableWriteOutcome::Durable(())));
        assert_eq!(
            fs::metadata(&destination).unwrap().permissions().mode() & 0o777,
            expected
        );
        no_temporaries(directory.path());
    }
}
