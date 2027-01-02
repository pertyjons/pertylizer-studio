use super::*;

#[test]
fn persistent_warnings_do_not_displace_project_errors() -> Result<(), RuntimeError> {
    let ui = crate::test_runtime();
    let console = Console::new(&ui);
    console.record(Source::Project, Level::Error, "Save failed");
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
        status.announce(Level::Warning, "Persistent notice".into())?;
    }
    let text = console.history.get()?.output(false, None, None, "").text;
    assert_eq!(text.lines().count(), 13);
    assert!(text.contains("Save failed"));
    Ok(())
}

#[test]
fn filters_keep_multiline_messages_together_and_ignore_case() -> Result<(), RuntimeError> {
    let ui = crate::test_runtime();
    let console = Console::new(&ui);
    console.record(Source::Audio, Level::Warning, "First\nÅngström");
    console.record(Source::Audio, Level::Error, "Second Ångström");
    console.record(Source::Project, Level::Warning, "Third Ångström");
    let history = console.history.get()?;
    let found = history
        .output(
            true,
            Some(Source::Audio),
            Some(Level::Warning),
            "  ångSTRÖM ",
        )
        .text;
    assert!(found.ends_with("[Warning] [Audio] First\nÅngström"));
    assert!(!found.contains("Second") && !found.contains("Third"));
    assert!(history.output(true, None, None, "absent").text.is_empty());
    assert!(
        history
            .output(false, None, None, "")
            .text
            .lines()
            .next()
            .is_some_and(|line| line.ends_with(" UTC [Project] Third Ångström"))
    );
    Ok(())
}

#[test]
fn activity_respects_console_limits_and_utf8_boundaries() -> Result<(), RuntimeError> {
    let ui = crate::test_runtime();
    let console = Console::new(&ui);
    for _ in 0..3 {
        console.record(Source::Audio, Level::Info, &"🎹".repeat(MAX_MESSAGE_BYTES));
    }
    let text = console.history.get()?.output(false, None, None, "").text;
    assert!(text.len() <= MAX_OUTPUT_BYTES);
    assert!(
        text.lines()
            .next()
            .is_some_and(|s| s.ends_with('…') && s.len() <= MAX_MESSAGE_BYTES)
    );
    console.record(Source::Project, Level::Error, &"x\n".repeat(MAX_LINES + 1));
    let history = console.history.get()?;
    assert_eq!(
        history.output(false, None, None, "").text.lines().count(),
        MAX_LINES
    );
    assert!(
        history
            .output(true, Some(Source::Audio), None, "")
            .text
            .is_empty()
    );
    Ok(())
}

#[test]
fn markers_follow_entry_starts_after_multiline_text_and_filtering() -> Result<(), RuntimeError> {
    let ui = crate::test_runtime();
    let console = Console::new(&ui);
    console.record(Source::Audio, Level::Error, "Stopped");
    console.record(Source::Project, Level::Info, "Opened");
    console.record(Source::Audio, Level::Warning, "Ångström\nSecond line");
    let history = console.history.get()?;
    let compact = history.output(false, None, None, "");
    let mut line_starts = compact.text.match_indices('\n').map(|(index, _)| index + 1);
    assert_eq!(
        compact.starts,
        [
            (0, Level::Warning),
            (line_starts.nth(1).unwrap(), Level::Info),
            (line_starts.next().unwrap(), Level::Error),
        ]
    );
    let errors = history.output(true, None, Some(Level::Error), "");
    assert_eq!(errors.starts, [(0, Level::Error)]);
    Ok(())
}

#[test]
fn editor_history_keeps_every_level_when_the_line_changes_before_paint() -> Result<(), RuntimeError>
{
    let ui = crate::test_runtime();
    let console = Console::new(&ui);
    let status = console.status(&ui, Source::Project).editor(&ui);
    status.set(Message::info("Saved"))?;
    status.set(Message::warning("Check the track"))?;
    status.set(Message::error("Edit failed"))?;
    status.set(Message::error("Edit failed"))?;
    status.set(Message::default())?;
    assert!(status.get()?.is_empty());
    let history = console.history.get()?;
    assert_eq!(history.output(false, None, None, "").starts.len(), 3);
    for (level, expected) in [
        (Level::Info, "Saved"),
        (Level::Warning, "Check the track"),
        (Level::Error, "Edit failed"),
    ] {
        let log = history.output(true, Some(Source::Project), Some(level), "");
        assert_eq!(log.starts, [(0, level)]);
        assert!(log.text.ends_with(expected));
    }
    Ok(())
}

#[test]
fn playback_warnings_keep_their_own_limits_and_search_results() -> Result<(), RuntimeError> {
    let ui = crate::test_runtime();
    let console = Console::new(&ui);
    let status = console
        .status(&ui, Source::Audio)
        .with_level(Level::Warning);
    let warnings = [
        "a".repeat(3000),
        "b".repeat(2000),
        "Loop · missing lane".into(),
    ];
    status.set_messages(&warnings)?;
    status.set_messages(&warnings)?;
    assert_eq!(status.get()?, warnings.join(" · "));
    status.set_messages(&[])?;
    let entries = console.entries()?;
    assert_eq!(entries.len(), 3);
    for (entry, expected) in entries.iter().zip(warnings.iter().rev()) {
        assert_eq!(&entry.message, expected);
        assert_eq!(entry.level, Level::Warning);
        assert_eq!(entry.elapsed, entries[0].elapsed);
    }
    let history = console.history.get()?;
    let result = history.output(true, Some(Source::Audio), Some(Level::Warning), "lane");
    assert_eq!(result.starts, [(0, Level::Warning)]);
    assert!(result.text.ends_with("[Audio] Loop · missing lane"));
    assert!(result.text.contains(" UTC +"));
    Ok(())
}

#[test]
fn identical_footer_text_can_represent_different_warnings() -> Result<(), RuntimeError> {
    let ui = crate::test_runtime();
    let console = Console::new(&ui);
    let status = console
        .status(&ui, Source::Audio)
        .with_level(Level::Warning);
    let single = "A · B";
    let pair = ["A".to_owned(), "B".to_owned()];

    status.set(single.into())?;
    status.set_messages(&pair)?;
    status.clone().set_messages(&pair)?;
    assert_eq!(status.get()?, single);
    status.set_messages(&[single.into()])?;
    status.set(single.into())?;
    assert_eq!(status.get()?, single);

    let entries = console.entries()?;
    let texts: Vec<_> = entries.iter().map(|entry| entry.message.as_str()).collect();
    assert_eq!(texts, [single, "B", "A", single]);
    Ok(())
}
