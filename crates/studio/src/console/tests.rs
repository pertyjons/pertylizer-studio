use super::*;

#[test]
fn persistent_warnings_do_not_displace_project_errors() -> Result<(), RuntimeError> {
    let ui = crate::test_runtime();
    let console = Console::new(&ui);
    console.print(Source::Project, "Save failed");
    for source in [
        Source::Project,
        Source::History,
        Source::Audio,
        Source::Recovery,
    ] {
        let status = console.status(&ui, source);
        for _ in 0..=MAX_LINES {
            status.set("Persistent notice".into())?;
        }
        status.set(String::new())?;
        status.set("Persistent notice".into())?;
        status.announce("Persistent notice".into())?;
    }
    let text = console.output.get()?;
    assert_eq!(text.lines().count(), 13);
    assert!(text.contains("Save failed"));
    Ok(())
}
