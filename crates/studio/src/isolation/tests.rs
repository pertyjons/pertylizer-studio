use super::*;

#[test]
fn the_clipboard_ends_with_the_process() -> Result<(), pert_ui::ClipboardError> {
    use pert_ui::Clipboard;
    let mut clipboard = LabClipboard::default();
    assert!(clipboard.read_text().is_err());
    clipboard.write_text("lab")?;
    assert_eq!(clipboard.read_text()?, "lab");
    Ok(())
}
