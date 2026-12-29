use super::*;

#[test]
fn activity_reads_hidden_console_without_changing_ui_or_revision() -> Checked {
    let mut lab = Lab::open(
        crate::song::Song::phrase_lab().map_err(crate::document::app_error)?,
        false,
    )?;
    lab.click("play")?;
    let (before, revision) = (lab.ui.inspect().components, lab.revision()?);
    let page = lab.tool("studio_activity", json!({}))??;
    let entries = page["entries"].as_array().ok_or("entries")?;
    assert!(
        entries.iter().any(|e| e["level"] == "Error"
            && e["source"] == "Audio"
            && e["elapsed_ms"].is_u64()
            && e["message"].as_str().is_some_and(|s| !s.is_empty())),
        "{page}"
    );
    assert_eq!(lab.ui.inspect().components, before);
    assert_eq!(lab.revision()?, revision);
    lab.link.end();
    let after = lab.tool("studio_activity", json!({}))?;
    assert!(matches!(after, Err(ToolError::Closed)), "{after:?}");
    Ok(())
}

#[test]
fn bad_requests_are_refused_with_a_reason() -> Checked {
    let mut lab = Lab::new()?;
    for (tool, arguments, code, reason) in [
        (
            "studio_activity",
            json!({"unknown":1}),
            "invalid_arguments",
            "unknown",
        ),
        ("studio_activity", json!({"offset":-1}), "application", "-1"),
        (
            "studio_activity",
            json!({"offset":999}),
            "application",
            "offset",
        ),
        (
            "studio_playback",
            json!({}),
            "application",
            "Start playback",
        ),
        (
            "studio_measure",
            json!({"steps":0}),
            "application",
            "from 1 to 200",
        ),
        (
            "studio_measure",
            json!({"steps":201}),
            "application",
            "from 1 to 200",
        ),
        (
            "studio_measure",
            json!({"save":true}),
            "application",
            "no audio",
        ),
        (
            "studio_measure",
            json!({"compare":true}),
            "application",
            "no audio",
        ),
    ] {
        let error = lab.tool(tool, arguments)?.expect_err(tool);
        assert_eq!(error.code(), code, "{tool}: {error}");
        assert!(error.to_string().contains(reason), "{tool}: {error}");
    }
    assert!(lab.taken.take().is_none());
    Ok(())
}

/// Without this, revealing would fail for good once a project was opened.
#[test]
fn the_tools_follow_an_opened_project() -> Checked {
    let boxed = crate::document::app_error;
    let folder = tempfile::tempdir()?;
    let path = folder.path().join("Second.ptz.zip");
    let second = crate::song::Song::connection_lab().map_err(boxed)?;
    let saved = second.save_native(&path).map_err(boxed)?;
    assert!(matches!(saved, crate::song::SaveOutcome::Durable));
    let mut lab = Lab::new()?;
    let state = |lab: &mut Lab| -> Checked<Value> {
        Ok(lab.tool("ui_info", json!({}))??["state"]["revision"].clone())
    };
    let before = state(&mut lab)?;
    assert_eq!(before, lab.revision()?);
    let play = lab.control("play")?["id"].clone();
    lab.input(json!([{"do":"reveal","id":play}]))?;
    lab.app.open(&mut lab.ui, path)?;
    lab.click("accept")?;
    let start = Instant::now();
    while lab.revision()? == before {
        assert!(start.elapsed() < Duration::from_secs(10), "not opened");
        lab.ui.flush_windows(lab.ui.now())?;
    }
    let old = lab.tool("ui_input", json!({"steps":[{"do":"hover","id":play}]}))?;
    assert_eq!(old.map_err(|e| e.code()), Err("gone"));
    assert_eq!(state(&mut lab)?, lab.revision()?);
    let play = lab.control("play")?["id"].clone();
    lab.input(json!([{"do":"reveal","id":play}]))?;
    lab.tool("studio_activity", json!({}))??;
    Ok(())
}

#[test]
fn activity_paging_preserves_escaped_messages_and_rejects_bad_offsets() -> Checked {
    use crate::console::{Console, Level, Source};
    let ui = crate::test_runtime();
    let console = Console::new(&ui);
    let text = format!("{}🎹{}", "\\".repeat(3071), "\"".repeat(900));
    for _ in 0..2 {
        console.record(Source::Audio, Level::Warning, &text);
    }
    let snapshot = activity::Snapshot::new(console.entries()?);
    console.record(Source::Project, Level::Info, "Newer");
    let mut offset = 0;
    let mut messages = Vec::new();
    let mut current = String::new();
    loop {
        let page = snapshot.page(offset)?;
        assert!(activity::encoded(&page) <= activity::RESULT);
        for row in page["entries"].as_array().ok_or("entries")? {
            current.push_str(row["message"].as_str().ok_or("message")?);
            if row["continued"] == false {
                messages.push(std::mem::take(&mut current));
            }
        }
        let Some(next) = page["next_offset"].as_u64() else {
            break;
        };
        assert_eq!(page["truncated"], true);
        let next = usize::try_from(next)?;
        assert!(next > offset);
        offset = next;
    }
    assert!(offset > 0);
    assert_eq!(messages, [text.clone(), text]);
    assert!(snapshot.page(usize::MAX).is_err());
    for bad in [
        json!({"offset":-1}),
        json!({"unknown":1}),
        json!({"offset":null}),
    ] {
        assert!(serde_json::from_value::<tools::Activity>(bad).is_err());
    }
    Ok(())
}
