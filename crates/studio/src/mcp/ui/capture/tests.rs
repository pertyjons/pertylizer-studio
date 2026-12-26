use super::*;
use pert_ui::host::FrameImage;

fn image(width: u32, height: u32) -> Result<FrameImage, Error> {
    let bytes = usize::try_from(width * height * 4)?;
    Ok(FrameImage::new(width, height, vec![0; bytes])?)
}

#[test]
fn images_are_private_counted_and_removed() -> Result<(), Error> {
    let parent = tempfile::tempdir()?;
    let images = Images::create_in(parent.path())?;
    let mode = |path: &Path| -> Result<u32, Error> {
        Ok(std::fs::metadata(path)?.permissions().mode() & 0o777)
    };
    assert_eq!(mode(&images.0.path)?, 0o700);
    let small = Encoded::new(&image(2, 2)?).map_err(|r| r.message)?;
    let first = Encoded::sound(vec![0; 8]).map_err(|r| r.message)?;
    let path = images.write(&first).map_err(|r| r.message)?;
    assert_eq!(mode(&path)?, 0o600);
    assert_eq!(path.extension().and_then(|kind| kind.to_str()), Some("wav"));
    assert!(Encoded::sound(vec![0; FILE + 1]).is_err());
    for _ in 1..IMAGES {
        let path = images.write(&small).map_err(|r| r.message)?;
        assert_eq!(mode(&path)?, 0o600);
    }
    let sound = Encoded::sound(vec![0; 8]).map_err(|r| r.message)?;
    assert_eq!(images.write(&sound).unwrap_err().code, Code::CaptureLimit);
    assert_eq!(images.check().unwrap_err().code, Code::CaptureLimit);
    assert_eq!(images.write(&small).unwrap_err().code, Code::CaptureLimit);
    images.remove()?;
    assert_eq!(std::fs::read_dir(parent.path())?.count(), 0);
    Ok(())
}

#[test]
fn a_start_removes_only_abandoned_directories() -> Result<(), Error> {
    let parent = tempfile::tempdir()?;
    let live = Images::create_in(parent.path())?;
    let abandoned = parent.path().join(format!("{PREFIX}gone"));
    std::fs::create_dir(&abandoned)?;
    std::fs::write(abandoned.join("01.png"), "old")?;
    std::fs::write(abandoned.join(MARK), signature(&abandoned)?)?;
    let unrelated = parent.path().join(format!("{PREFIX}backup"));
    std::fs::create_dir(&unrelated)?;
    std::fs::write(unrelated.join("01.png"), "kept")?;
    let other = parent.path().join("other");
    std::fs::create_dir(&other)?;
    std::fs::write(other.join("01.png"), "kept")?;
    std::os::unix::fs::symlink(&other, parent.path().join(format!("{PREFIX}link")))?;
    let left = parent.path().join(format!("{PREFIX}lab"));
    std::fs::create_dir_all(left.join(PROJECTS))?;
    std::fs::write(left.join(PROJECTS).join("song.ptz.zip"), "old")?;
    std::fs::write(left.join(MARK), signature(&left)?)?;
    // More than the copy was put here, so none of it is removed.
    let foreign = parent.path().join(format!("{PREFIX}foreign"));
    std::fs::create_dir_all(foreign.join(PROJECTS).join("mine"))?;
    std::fs::write(foreign.join(PROJECTS).join("song.ptz.zip"), "kept")?;
    std::fs::write(foreign.join(MARK), signature(&foreign)?)?;
    let led = parent.path().join(format!("{PREFIX}led"));
    std::fs::create_dir(&led)?;
    std::os::unix::fs::symlink(&other, led.join(PROJECTS))?;
    std::fs::write(led.join(MARK), signature(&led)?)?;
    // The same names in a directory that no lab made.
    let alike = parent.path().join(format!("{PREFIX}alike"));
    std::fs::create_dir_all(alike.join(PROJECTS))?;
    std::fs::write(alike.join(PROJECTS).join("song.ptz.zip"), "kept")?;
    std::fs::write(alike.join(MARK), "")?;
    // A start neither waits for a pipe nor locks a file that has another name.
    let pipe = parent.path().join(format!("{PREFIX}pipe"));
    std::fs::create_dir(&pipe)?;
    let kind = rustix::fs::FileType::Fifo;
    let mode = rustix::fs::Mode::RUSR;
    rustix::fs::mknodat(rustix::fs::CWD, pipe.join(MARK), kind, mode, 0)?;
    let twin = parent.path().join(format!("{PREFIX}twin"));
    std::fs::create_dir(&twin)?;
    std::fs::write(other.join("mark"), signature(&twin)?)?;
    std::fs::hard_link(other.join("mark"), twin.join(MARK))?;
    let next = Images::create_in(parent.path())?;
    assert!(!abandoned.exists() && !left.exists());
    assert!(pipe.exists() && twin.exists());
    assert_eq!(
        std::fs::read(alike.join(PROJECTS).join("song.ptz.zip"))?,
        b"kept"
    );
    assert_eq!(
        std::fs::read(foreign.join(PROJECTS).join("song.ptz.zip"))?,
        b"kept"
    );
    assert!(live.0.path.exists() && next.0.path.exists());
    for kept in [other, unrelated] {
        assert_eq!(std::fs::read(kept.join("01.png"))?, b"kept");
    }
    Ok(())
}

#[test]
fn a_hidpi_window_fits_and_a_larger_frame_is_refused() {
    assert!(check_pixels(2560, 1640).is_ok());
    assert!(check_pixels(3840, 2160).is_ok());
    assert_eq!(
        check_pixels(7680, 4320).unwrap_err().code,
        Code::CaptureLimit
    );
    assert!(check_pixels(u32::MAX, u32::MAX).is_err());
}

#[test]
fn a_late_image_is_not_kept() -> Result<(), Error> {
    let parent = tempfile::tempdir()?;
    let images = Images::create_in(parent.path())?;
    let late = images
        .save(image(2, 2)?, Instant::now(), Lease::new())
        .unwrap_err();
    assert_eq!(late.code, Code::CaptureFailed);
    let revoked = Lease::new();
    revoked.revoke();
    let end = Instant::now() + TIME;
    assert!(images.save(image(2, 2)?, end, revoked).is_err());
    let path = images
        .save(image(2, 2)?, Instant::now() + TIME, Lease::new())
        .map_err(|r| r.message)?;
    assert_eq!(path.file_name().and_then(|n| n.to_str()), Some("01.png"));
    Ok(())
}

#[test]
fn a_directory_that_json_cannot_name_is_refused() -> Result<(), Error> {
    use std::{ffi::OsStr, os::unix::ffi::OsStrExt};
    let parent = tempfile::tempdir()?;
    let odd = parent.path().join(OsStr::from_bytes(b"\xff"));
    std::fs::create_dir(&odd)?;
    assert!(Images::create_in(&odd).is_err());
    assert_eq!(std::fs::read_dir(&odd)?.count(), 0);
    Ok(())
}

#[test]
fn a_project_that_a_start_would_remove_is_recognized() -> Result<(), Error> {
    let parent = tempfile::tempdir()?;
    let images = Images::create_in(parent.path())?;
    assert!(Images::sweeps(&images.projects()?.join("song.ptz.zip")));
    assert!(!Images::sweeps(&parent.path().join("song.ptz.zip")));
    let named = parent.path().join(format!("{PREFIX}demo.ptz.zip"));
    assert!(!Images::sweeps(&named), "only a name");
    images.remove()
}

#[test]
fn a_replaced_directory_is_neither_written_nor_removed() -> Result<(), Error> {
    let parent = tempfile::tempdir()?;
    let images = Images::create_in(parent.path())?;
    let path = images.0.path.clone();
    let other = parent.path().join("other");
    std::fs::create_dir_all(other.join(PROJECTS))?;
    std::fs::write(other.join(PROJECTS).join("song.ptz.zip"), "kept")?;
    std::fs::write(other.join("01.png"), "kept")?;
    std::fs::rename(&path, parent.path().join("moved"))?;
    std::os::unix::fs::symlink(&other, &path)?;
    let sound = Encoded::sound(vec![1]).map_err(|_| "sound")?;
    assert!(images.write(&sound).is_err() && images.remove().is_err());
    images.discard(&path.join("01.png"));
    assert_eq!(std::fs::read_dir(&other)?.count(), 2);
    assert_eq!(
        std::fs::read(other.join(PROJECTS).join("song.ptz.zip"))?,
        b"kept"
    );

    // Nor when it is the directory of another session.
    let live = Images::create_in(parent.path())?;
    std::fs::remove_file(&path)?;
    std::fs::rename(&live.0.path, &path)?;
    assert!(images.write(&sound).is_err() && images.remove().is_err());
    assert!(path.join(MARK).exists());
    Ok(())
}

#[test]
fn only_the_copy_of_a_project_ends_with_the_session() -> Result<(), Error> {
    let parent = tempfile::tempdir()?;
    let images = Images::create_in(parent.path())?;
    std::fs::write(images.projects()?.join("song.ptz.zip"), "copy")?;
    images.remove()?;
    assert!(!images.0.path.exists());

    for at_exit in [true, false] {
        let images = Images::create_in(parent.path())?;
        let (path, folder) = (images.0.path.clone(), images.projects()?);
        std::fs::write(folder.join("song.ptz.zip"), "copy")?;
        std::fs::write(folder.join("mine.ptz.zip"), "saved")?;
        if at_exit {
            images.remove()?;
        } else {
            // As after a crash.
            drop(images);
        }
        for _ in 0..2 {
            Images::create_in(parent.path())?.remove()?;
            assert_eq!(std::fs::read(folder.join("mine.ptz.zip"))?, b"saved");
        }
        assert!(!path.join(MARK).exists());
    }
    Ok(())
}
