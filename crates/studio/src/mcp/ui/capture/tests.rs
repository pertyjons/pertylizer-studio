use super::*;
use pert_ui::host::FrameImage;

/// Writes the mark of a session that ended without cleaning up.
fn abandon(directory: &Path, made: &[Made]) -> Result<(), Error> {
    let mut text = signature(directory)?.into_bytes();
    for file in made {
        text.push(b'\n');
        serde_json::to_writer(&mut text, file)?;
    }
    Ok(std::fs::write(directory.join(MARK), text)?)
}

fn output(directory: &Path, name: &str) -> Result<Made, Error> {
    let identity = Identity::from(&std::fs::metadata(directory.join(name))?);
    let name = name.into();
    Ok(Made::Output { name, identity })
}

fn copy() -> Made {
    let name = "song.ptz.zip".into();
    Made::Copy { name }
}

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
    abandon(&abandoned, &[output(&abandoned, "01.png")?])?;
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
    abandon(&left, &[copy()])?;
    // More than the copy was put here, so none of it is removed.
    let foreign = parent.path().join(format!("{PREFIX}foreign"));
    std::fs::create_dir_all(foreign.join(PROJECTS).join("mine"))?;
    std::fs::write(foreign.join(PROJECTS).join("song.ptz.zip"), "kept")?;
    abandon(&foreign, &[copy()])?;
    let led = parent.path().join(format!("{PREFIX}led"));
    std::fs::create_dir(&led)?;
    std::os::unix::fs::symlink(&other, led.join(PROJECTS))?;
    std::fs::write(other.join("song.ptz.zip"), "kept")?;
    abandon(&led, &[copy()])?;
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
    assert_eq!(std::fs::read(other.join("song.ptz.zip"))?, b"kept");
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
    let sweeps = |path: &Path| -> Result<bool, Error> {
        let file = std::fs::metadata(path)?;
        Ok(Images::sweeps_in(parent.path(), path, &file)?)
    };
    let (path, _) = images.copy("song.ptz.zip")?;
    assert!(sweeps(&path)?);
    // The same file by another path, as through a second mount.
    let alias = parent.path().join("alias.ptz.zip");
    std::fs::hard_link(&path, &alias)?;
    assert!(sweeps(&alias)?);
    let named = parent.path().join(format!("{PREFIX}demo.ptz.zip"));
    std::fs::write(&named, "mine")?;
    assert!(!sweeps(&named)?, "only a name");
    // A folder that cannot be listed does not stop a start.
    let closed = images.0.path.join("closed");
    std::fs::create_dir(&closed)?;
    std::fs::set_permissions(&closed, std::fs::Permissions::from_mode(0o000))?;
    assert!(!sweeps(&named)?);
    std::fs::remove_dir(&closed)?;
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
    // A save puts another file in place of the copy.
    let images = Images::create_in(parent.path())?;
    let (path, _) = images.copy("song\n1.ptz.zip")?;
    let saved = parent.path().join("saved");
    std::fs::write(&saved, "saved")?;
    std::fs::rename(&saved, &path)?;
    images.remove()?;
    assert!(!images.0.path.exists());

    for at_exit in [true, false] {
        let images = Images::create_in(parent.path())?;
        let path = images.0.path.clone();
        let (song, _) = images.copy("song.ptz.zip")?;
        let mine = song.with_file_name("mine.ptz.zip");
        std::fs::write(&mine, "saved")?;
        if at_exit {
            images.remove()?;
        } else {
            // As after a crash.
            drop(images);
        }
        for _ in 0..2 {
            Images::create_in(parent.path())?.remove()?;
            assert_eq!(std::fs::read(&mine)?, b"saved");
        }
        assert!(!path.join(MARK).exists());
    }
    Ok(())
}

#[test]
fn a_file_saved_under_the_name_of_an_output_is_kept() -> Result<(), Error> {
    let parent = tempfile::tempdir()?;
    let sound = Encoded::sound(vec![1; 8]).map_err(|r| r.message)?;
    for at_exit in [true, false] {
        let images = Images::create_in(parent.path())?;
        let path = images.0.path.clone();
        // One before the session used the name, and one in place of its file.
        std::fs::write(path.join("01.wav"), "mine")?;
        assert!(images.write(&sound).is_err());
        let second = images.write(&sound).map_err(|r| r.message)?;
        let third = images.write(&sound).map_err(|r| r.message)?;
        let export = path.join("export");
        std::fs::write(&export, [2; 8])?;
        std::fs::rename(&export, &second)?;
        if at_exit {
            images.remove()?;
        } else {
            drop(images);
            Images::create_in(parent.path())?.remove()?;
        }
        assert_eq!(std::fs::read(path.join("01.wav"))?, b"mine");
        assert_eq!(std::fs::read(&second)?, [2; 8]);
        assert!(!third.exists() && !path.join(MARK).exists());
    }
    Ok(())
}

#[test]
fn a_removal_cut_short_never_takes_a_later_file() -> Result<(), Error> {
    let parent = tempfile::tempdir()?;
    let images = Images::create_in(parent.path())?;
    let path = images.0.path.clone();
    let (song, _) = images.copy("song.ptz.zip")?;
    // Fails after the copy is gone, as if the process ended there.
    std::fs::create_dir(path.join("01.png"))?;
    images.list(&output(&path, "01.png")?)?;
    assert!(images.remove().is_err() && !song.exists());
    assert!(path.join(MARK).exists() && song.parent().is_some_and(Path::exists));
    drop(images);
    std::fs::write(&song, "saved later")?;
    Images::create_in(parent.path())?.remove()?;
    assert_eq!(std::fs::read(&song)?, b"saved later");
    Ok(())
}

#[test]
fn a_list_that_was_cut_short_keeps_its_file() -> Result<(), Error> {
    let parent = tempfile::tempdir()?;
    let images = Images::create_in(parent.path())?;
    (&images.0.lock).write_all(b"\n{\"Copy\":{\"na")?;
    images.list(&copy())?;
    assert_eq!(made(&images.owned()?)?, [copy()]);
    (&images.0.lock).write_all(b"\n{\"Copy\":{\"name\":\"a\",\"more\":1}}\n{\"Copy\":{}}")?;
    assert_eq!(made(&images.owned()?)?, [copy()]);
    images.remove()
}
