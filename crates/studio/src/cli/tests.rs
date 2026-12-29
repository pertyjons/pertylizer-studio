#[cfg(target_os = "linux")]
use super::*;

#[cfg(target_os = "linux")]
#[test]
fn a_lab_gets_its_own_copy_of_a_project() -> Result<(), document::Error> {
    use std::os::unix::fs::PermissionsExt;
    let home = tempfile::tempdir()?;
    let parent = tempfile::tempdir()?;
    let session = || mcp::ui::Images::create_in(parent.path());
    let images = session()?;
    let original = home.path().join("song.ptz.zip");
    std::fs::write(&original, "project")?;
    std::fs::set_permissions(&original, std::fs::Permissions::from_mode(0o444))?;
    // The copy can be saved over although the original is read-only.
    let copy = copy_project(&original, &images)?;
    assert!(copy.starts_with(parent.path()) && copy.ends_with("song.ptz.zip"));
    assert_eq!(
        std::fs::metadata(&copy)?.permissions().mode() & 0o777,
        0o600
    );
    std::fs::write(&copy, "changed")?;
    assert_eq!(std::fs::read_to_string(&original)?, "project");
    // A copy never replaces a file.
    assert!(copy_project(&original, &images).is_err());

    let link = home.path().join("Link.PTZ.zip");
    std::os::unix::fs::symlink(&original, &link)?;
    let copy = copy_project(&link, &session()?)?;
    assert!(std::fs::symlink_metadata(copy)?.is_file());

    // Opening a pipe would wait for someone to write to it.
    let pipe = home.path().join("pipe.ptz.zip");
    rustix::fs::mknodat(
        rustix::fs::CWD,
        &pipe,
        rustix::fs::FileType::Fifo,
        rustix::fs::Mode::RUSR,
        0,
    )?;
    let directory = home.path().join("folder.ptz.zip");
    std::fs::create_dir(&directory)?;
    for wrong in [
        directory,
        pipe,
        home.path().join("missing.ptz.zip"),
        home.path().join("song.wav"),
        home.path().join(".."),
    ] {
        assert!(copy_project(&wrong, &session()?).is_err());
    }
    Ok(())
}

#[cfg(target_os = "linux")]
#[test]
fn an_original_that_studio_could_remove_is_refused() -> Result<(), document::Error> {
    let home = tempfile::tempdir()?;
    let recovery = home.path().join("recovery");
    let line = recovery.join("line");
    let original = line.join("song.ptz.zip");
    std::fs::create_dir_all(&line)?;
    std::fs::write(&original, "project")?;
    let link = home.path().join("link.ptz.zip");
    std::os::unix::fs::symlink(&original, &link)?;
    assert!(refuse_disposable(&original, &recovery).is_err());
    assert!(refuse_disposable(&link, &recovery).is_err());
    // The same file by a path outside the folder, as through a second mount.
    let alias = home.path().join("alias.ptz.zip");
    std::fs::hard_link(&original, &alias)?;
    assert!(refuse_disposable(&alias, &recovery).is_err());
    let own = home.path().join("song.ptz.zip");
    std::fs::write(&own, "project")?;
    refuse_disposable(&own, &recovery)?;
    refuse_disposable(&own, &home.path().join("missing"))
}
