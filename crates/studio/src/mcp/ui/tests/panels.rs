//! Panels around the note editors, as a client meets them.
use super::*;

fn arrangement() -> Checked<Lab> {
    let song = crate::app::arrangement_lab().map_err(|e| e.to_string())?;
    Lab::open(song, false)
}

#[test]
fn the_note_row_starts_open_only_where_the_editor_has_room() -> Checked {
    let mut lab = arrangement()?;
    lab.pick("views", "Patterns")?;
    assert_eq!(lab.control("note-editor-inspect")?["value"], true);
    lab.pick("views", "Arrangement")?;
    assert_eq!(lab.control("embedded-roll-inspect")?["value"], false);
    Ok(())
}

#[test]
fn the_note_list_counts_what_the_filter_shows() -> Checked {
    let mut lab = arrangement()?;
    lab.pick("views", "Patterns")?;
    lab.pick("stripe-right", "Note List")?;
    let count = |lab: &mut Lab| -> Checked<String> {
        let status = lab.control("note-list-status")?;
        let text = status["name"].as_str().ok_or("status")?;
        Ok(text.split(" · ").next().unwrap_or_default().to_owned())
    };
    assert_eq!(count(&mut lab)?, "4 notes");
    lab.click("toggle-filter")?;
    let filter = lab.control("filter")?["id"].clone();
    lab.input(json!([{"do":"click","id":filter},{"do":"text","id":filter,"text":"E4"}]))?;
    assert_eq!(count(&mut lab)?, "1 of 4 notes");
    Ok(())
}

#[test]
fn a_note_list_below_leaves_room_for_the_notes() -> Checked {
    let mut lab = arrangement()?;
    lab.pick("views", "Patterns")?;
    lab.pick("stripe-right", "Note List")?;
    let stripe = lab.control("stripe-right")?;
    let edge = |value: &Value| -> Checked<[f64; 4]> { Ok(serde_json::from_value(value.clone())?) };
    // Both the editor and the window have a stripe at the bottom.
    let panels = lab.control("patterns-panels")?;
    let [_, _, _, height] = edge(&panels["bounds"])?;
    let to = at(&panels, 400., height - 16.)?;
    lab.input(json!([
        {"do":"drag","id":stripe["id"],"item_name":"Note List","to_id":panels["id"],"to":to},
    ]))?;
    let list = edge(&lab.control("note-list")?["bounds"])?;
    let editor = edge(&lab.control("note-editor-viewport")?["bounds"])?;
    assert!(list[1] >= editor[1] + editor[3], "{list:?} {editor:?}");
    assert!(editor[3] >= 150., "{editor:?}");
    assert!(list[3] >= 120., "{list:?}");
    Ok(())
}

#[test]
fn a_transform_message_replaces_the_hint_without_moving_the_buttons() -> Checked {
    let mut lab = arrangement()?;
    lab.pick("views", "Patterns")?;
    lab.pick("stripe-right", "Transform")?;
    // The lowest pitch of the first step holds the pattern's first note.
    let roll = lab.control("note-editor")?;
    let [_, _, _, height]: [f64; 4] = serde_json::from_value(roll["bounds"].clone())?;
    let note = at(&roll, 76., 54. + (height - 54.) * 12.5 / 13.)?;
    lab.input(json!([{"do":"click","id":roll["id"],"at":note}]))?;
    let hint = lab.control("transform-status")?;
    assert_eq!(hint["name"], "Swing delays alternate grid lines.");
    let before = lab.control("transform-preview")?["bounds"].clone();
    // The fields start on a grid the notes already follow.
    lab.click("transform-preview")?;
    let status = lab.control("transform-status")?;
    assert_eq!(status["name"], "No notes would change");
    assert_eq!(status["bounds"], hint["bounds"]);
    assert_eq!(lab.control("transform-preview")?["bounds"], before);
    Ok(())
}

#[test]
fn a_number_is_typed_over_and_escape_keeps_it() -> Checked {
    let mut lab = arrangement()?;
    lab.pick("views", "Patterns")?;
    lab.pick("stripe-right", "Transform")?;
    let number = |lab: &mut Lab| -> Checked<Value> {
        let form = lab.control("transform-properties")?["id"].clone();
        let found = lab.inspect(json!({"within":form,"role":"NumberInput"}))?;
        Ok(found.first().ok_or("number")?.clone())
    };
    let before = number(&mut lab)?["value"]["number"].clone();
    for (key, expected) in [("Escape", before), ("Enter", json!(37))] {
        let id = number(&mut lab)?["id"].clone();
        lab.input(json!([
            {"do":"click","id":id},
            {"do":"text","text":"37"},
            {"do":"key","key":key},
        ]))?;
        assert_eq!(number(&mut lab)?["value"]["number"], expected, "{key}");
    }
    // Without the focus, and as one step.
    lab.press("Tab")?;
    assert_ne!(number(&mut lab)?["focused"], true);
    let id = number(&mut lab)?["id"].clone();
    lab.input(json!([{"do":"set_value","id":id,"value":41}]))?;
    assert_eq!(number(&mut lab)?["value"]["number"], 41);
    Ok(())
}
