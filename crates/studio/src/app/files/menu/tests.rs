use super::*;

#[test]
fn an_export_is_offered_a_name_that_is_free() -> Result<(), std::io::Error> {
    let folder = tempfile::tempdir()?;
    assert_eq!(unused_wav(folder.path()), "Render.wav");
    std::fs::write(folder.path().join("Render.wav"), b"")?;
    assert_eq!(unused_wav(folder.path()), "Render 2.wav");
    std::fs::write(folder.path().join("Render 2.wav"), b"")?;
    assert_eq!(unused_wav(folder.path()), "Render 3.wav");
    Ok(())
}
