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
    let toggle = lab.target("toggle-filter")?;
    lab.input(&toggle, json!([{"do":"click"}]))?;
    let filter = lab.target("filter")?;
    lab.input(&filter, json!([{"do":"click"},{"do":"text","text":"E4"}]))?;
    assert_eq!(count(&mut lab)?, "1 of 4 notes");
    Ok(())
}

#[test]
fn a_note_list_below_leaves_room_for_the_notes() -> Checked {
    let mut lab = arrangement()?;
    lab.pick("views", "Patterns")?;
    lab.pick("stripe-right", "Note List")?;
    let stripe = lab.control("stripe-right")?;
    let icon = stripe["items"]
        .as_array()
        .and_then(|items| items.iter().find(|item| item["name"] == "Note List"))
        .ok_or("Note List")?;
    let edge = |value: &Value| -> Checked<[f32; 4]> { Ok(serde_json::from_value(value.clone())?) };
    let from = edge(&stripe["bounds"])?;
    // Both the editor and the window have a stripe at the bottom.
    let panels = edge(&lab.control("patterns-panels")?["bounds"])?;
    let target = stripe["target"].as_str().ok_or("target")?;
    lab.input(
        target,
        json!([{"do":"drag","from":icon["at"],"to":{
            "x": panels[0] + 400. - from[0],
            "y": panels[1] + panels[3] - 16. - from[1],
        }}]),
    )?;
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
    let [_, _, _, height]: [f32; 4] = serde_json::from_value(roll["bounds"].clone())?;
    let target = roll["target"].as_str().ok_or("target")?;
    lab.input(
        target,
        json!([{"do":"click","at":{"x":76.,"y":54. + (height - 54.) * 12.5 / 13.}}]),
    )?;
    let hint = lab.control("transform-status")?;
    assert_eq!(hint["name"], "Swing delays alternate grid lines.");
    let before = lab.control("transform-preview")?["bounds"].clone();
    // The fields start on a grid the notes already follow.
    let preview = lab.target("transform-preview")?;
    lab.input(&preview, json!([{"do":"click"}]))?;
    let status = lab.control("transform-status")?;
    assert_eq!(status["name"], "No notes would change");
    assert_eq!(status["bounds"], hint["bounds"]);
    assert_eq!(lab.control("transform-preview")?["bounds"], before);
    Ok(())
}

#[test]
fn typing_replaces_a_focused_number_and_escape_keeps_it() -> Checked {
    let mut lab = arrangement()?;
    lab.pick("views", "Patterns")?;
    lab.pick("stripe-right", "Transform")?;
    let number = |lab: &mut Lab| -> Checked<Value> {
        let form = lab.target("transform-properties")?;
        let found = lab.inspect(Inspect {
            within: Some(form),
            role: Some("number_input".into()),
            ..Inspect::default()
        })?;
        Ok(found["controls"][0].clone())
    };
    let before = number(&mut lab)?["value"]["number"].clone();
    for (key, expected) in [("Escape", before), ("Enter", json!(37))] {
        let control = number(&mut lab)?;
        let target = control["target"]
            .as_str()
            .ok_or_else(|| control.to_string())?;
        lab.input(
            target,
            json!([
                {"do":"click"},
                {"do":"key","code":"Digit3"},
                {"do":"key","code":"Digit7"},
                {"do":"key","code":key},
            ]),
        )?;
        assert_eq!(number(&mut lab)?["value"]["number"], expected, "{key}");
    }
    Ok(())
}
