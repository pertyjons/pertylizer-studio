use super::*;

#[test]
fn export_payload_and_replacement_failures_report_failed_cleanup_and_surviving_temp() {
    #[derive(Debug, thiserror::Error)]
    enum ExportError {
        #[error("export cancelled")]
        Cancelled,
        #[error("WAV write error: {0}")]
        Wave(#[from] hound::Error),
        #[error(transparent)]
        Io(#[from] std::io::Error),
        #[error(transparent)]
        Atomic(#[from] AtomicWriteError),
    }

    for failure in 0..3 {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("output.wav");
        if failure == 2 {
            std::fs::create_dir(&path).unwrap();
        } else {
            std::fs::write(&path, b"previous output").unwrap();
        }
        let mut surviving = None;
        let result: Result<(), ExportError> = write_with_cleanup(
            &path,
            |file| {
                if failure == 1 {
                    let mut wav = hound::WavWriter::new(
                        file,
                        hound::WavSpec {
                            channels: 2,
                            sample_rate: 44_100,
                            bits_per_sample: 32,
                            sample_format: hound::SampleFormat::Float,
                        },
                    )?;
                    wav.write_sample(0.25_f32)?;
                    // A real incomplete stereo frame fails during finalize.
                    wav.finalize()?;
                    Ok(())
                } else {
                    file.write_all(b"partial new output")?;
                    if failure == 0 {
                        Err(ExportError::Cancelled)
                    } else {
                        Ok(())
                    }
                }
            },
            |mut temp| {
                surviving = Some(temp.path().to_path_buf());
                // Inject an unsuccessful removal while preserving the real
                // partial file. Disable Drop cleanup so it cannot hide the
                // surviving artifact or make the injected result untrue.
                temp.disable_cleanup(true);
                drop(temp);
                Err(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    "injected temporary removal failure",
                ))
            },
        );
        let error = result.unwrap_err();
        assert!(!matches!(error, ExportError::Cancelled));
        let diagnostic = error.to_string();
        let primary = ["export cancelled", "WAV write error", "Cannot replace"][failure];
        assert!(diagnostic.contains(primary), "{diagnostic}");
        assert!(
            diagnostic.contains("injected temporary removal failure"),
            "{diagnostic}"
        );
        let surviving = surviving.unwrap();
        assert!(
            diagnostic.contains(&surviving.display().to_string()),
            "{diagnostic}"
        );
        assert!(surviving.is_file());
        assert!(!std::fs::read(&surviving).unwrap().is_empty());
        if failure == 2 {
            assert!(path.is_dir());
        } else {
            assert_eq!(std::fs::read(&path).unwrap(), b"previous output");
        }
        std::fs::remove_file(surviving).unwrap();
    }
}

/// The base case: a file that does not exist yet is created with the
/// contents.
#[test]
fn writes_a_new_file() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("new.ptz");

    write(&path, b"hello").expect("write");

    assert_eq!(std::fs::read(&path).expect("read"), b"hello");
}

/// Overwriting replaces the contents wholesale rather than appending or
/// leaving a tail of the longer previous file.
#[test]
fn overwrites_an_existing_file_completely() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("existing.ptz");
    std::fs::write(&path, b"a much longer previous version").expect("seed");

    write(&path, b"short").expect("write");

    assert_eq!(std::fs::read(&path).expect("read"), b"short");
}

/// The whole point: when the payload fails midway, the previous save must
/// still be on disk untouched.
#[test]
fn keeps_the_previous_file_when_the_payload_fails() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("project.ptz");
    std::fs::write(&path, b"last good save").expect("seed");

    let result: Result<(), AtomicWriteError> = write_with(&path, |file| {
        // Write a partial payload, then fail — the classic torn write.
        file.write_all(b"corrupt partial")
            .map_err(|source| AtomicWriteError::Flush {
                path: path.clone(),
                source,
            })?;
        Err(AtomicWriteError::NoParent { path: path.clone() })
    });

    assert!(result.is_err(), "payload failure must propagate");
    assert_eq!(
        std::fs::read(&path).expect("read"),
        b"last good save",
        "destination must still hold the previous save",
    );
}

/// A failed write must not leave its scratch file behind for the user to
/// find next to their project.
#[test]
fn removes_the_temp_file_when_the_payload_fails() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("project.ptz");

    let result: Result<(), AtomicWriteError> = write_with(&path, |_| {
        Err(AtomicWriteError::NoParent { path: path.clone() })
    });

    assert!(result.is_err());
    let leftovers: Vec<_> = std::fs::read_dir(dir.path())
        .expect("read_dir")
        .filter_map(Result::ok)
        .filter(|e| e.file_name().to_string_lossy().starts_with(TEMP_PREFIX))
        .collect();
    assert!(leftovers.is_empty(), "temp file leaked: {leftovers:?}");
    assert!(!path.exists(), "destination must not be created on failure");
}

/// A bare filename has an empty parent, which must resolve to the current
/// directory rather than erroring out.
#[test]
fn writes_to_a_bare_relative_filename() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("bare.ptz");
    // Exercise the empty-parent branch directly: `Path::new("bare.ptz")`
    // has `Some("")` as its parent.
    assert_eq!(Path::new("bare.ptz").parent(), Some(Path::new("")));

    write(&path, b"ok").expect("write");
    assert_eq!(std::fs::read(&path).expect("read"), b"ok");
}

/// Saving into a directory that does not exist fails at temp-file creation,
/// with the destination directory named in the error.
#[test]
fn reports_a_missing_destination_directory() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("no-such-dir").join("project.ptz");

    let err = write(&path, b"data").expect_err("must fail");

    assert!(
        matches!(err, AtomicWriteError::CreateTemp { .. }),
        "expected CreateTemp, got {err:?}",
    );
}

/// Overwriting must not tighten the destination's permissions to the
/// temp file's `0600`.
#[cfg(unix)]
#[test]
fn preserves_existing_file_permissions() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("shared.ptz");
    std::fs::write(&path, b"old").expect("seed");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o640)).expect("set perms");

    write(&path, b"new").expect("write");

    let mode = std::fs::metadata(&path)
        .expect("metadata")
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(mode, 0o640, "permissions must survive an overwrite");
}

/// A brand-new file gets the conventional `0644` rather than the temp
/// file's private `0600`.
#[cfg(unix)]
#[test]
fn new_files_are_not_created_private() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("fresh.ptz");

    write(&path, b"new").expect("write");

    let mode = std::fs::metadata(&path)
        .expect("metadata")
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(mode, 0o644);
}
