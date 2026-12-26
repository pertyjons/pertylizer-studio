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
    std::fs::write(abandoned.join(MARK), "")?;
    let unrelated = parent.path().join(format!("{PREFIX}backup"));
    std::fs::create_dir(&unrelated)?;
    std::fs::write(unrelated.join("01.png"), "kept")?;
    let other = parent.path().join("other");
    std::fs::create_dir(&other)?;
    std::fs::write(other.join("01.png"), "kept")?;
    std::os::unix::fs::symlink(&other, parent.path().join(format!("{PREFIX}link")))?;
    let next = Images::create_in(parent.path())?;
    assert!(!abandoned.exists());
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
