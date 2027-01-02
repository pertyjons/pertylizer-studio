use super::*;

#[test]
fn inspection_reads_cells_and_changes_nothing() -> Checked {
    let mut lab = Lab::new()?;
    lab.focus_tracker()?;
    let (before, revision) = (lab.ui.inspect().components, lab.revision()?);
    let all = lab.tool("ui_inspect", json!({}))??;
    assert!(all["matched"].as_u64().ok_or("matched")? > 50);
    let state = lab.tracker()?;
    assert_eq!(
        state["cells"][0],
        json!({"row":4,"voice":1,"note":"A3","velocity":83,"length":720,"offset":0})
    );
    assert_eq!(
        state["voices"][0]["fields_x"],
        json!([76, 124, 164, 229, 286])
    );
    assert_eq!(lab.ui.inspect().components, before);
    assert_eq!(lab.revision()?, revision);
    Ok(())
}

#[test]
fn recorded_chord_is_visible_while_held_and_one_undo() -> Checked {
    let mut lab = Lab::new()?;
    let before = lab.revision()?;
    lab.click("note-editor-step-record")?;
    lab.focus_tracker()?;
    let keys = |act: &str| ["Z", "C", "B"].map(|key| json!({"do":act,"key":key}));
    lab.input(json!(keys("key_down")))?;
    assert_eq!(
        lab.revision()?,
        before,
        "nothing is written before the last release"
    );
    let chord = lab.tracker()?["held_chord"].clone();
    assert_eq!(chord.as_array().ok_or("chord")?.len(), 3);
    lab.input(json!(keys("key_up")))?;
    let state = lab.tracker()?;
    let first: Vec<_> = state["cells"]
        .as_array()
        .ok_or("cells")?
        .iter()
        .filter(|cell| cell["row"] == 0)
        .map(|cell| cell["note"].clone())
        .collect();
    assert_eq!(Value::from(first), chord);
    lab.press("Primary+Z")?;
    let undone = lab.tracker()?;
    assert_eq!(undone["cells"][0]["row"], 4, "{undone}");
    Ok(())
}

/// Swedish `+` and `-` sit elsewhere than on a US keyboard. The key in the US
/// place of equals types something else, and changes nothing.
#[test]
fn minus_and_plus_follow_the_character_on_a_swedish_keyboard() -> Checked {
    use pert_ui::{
        KeyAction, KeyCode,
        host::{CommandKey, CommandKeyInput},
    };
    let mut lab = Lab::new()?;
    lab.focus_tracker()?;
    lab.input(json!([{"do":"key","key":"ArrowDown","count":4}]))?;
    assert_eq!(lab.tracker()?["cells"][0]["note"], "A3");
    // A client sends characters, so the places come from the window here.
    for (physical, typed, note) in [
        (KeyCode::Minus, '+', "A♯3"),
        (KeyCode::Slash, '-', "A3"),
        (KeyCode::Equal, '´', "A3"),
        (KeyCode::Slash, '-', "G♯3"),
    ] {
        for action in [KeyAction::Press, KeyAction::Release] {
            lab.ui.command_key_input(CommandKeyInput {
                physical,
                action,
                base: Some(CommandKey::Character(typed)),
                logical: Some(CommandKey::Character(typed)),
                has_text: true,
                composing: false,
            })?;
        }
        lab.ui.flush_windows(lab.ui.now())?;
        assert_eq!(
            lab.tracker()?["cells"][0]["note"],
            note,
            "{physical:?} {typed}"
        );
    }
    for (key, note) in [("+", "A3"), ("-", "G♯3")] {
        lab.press(key)?;
        assert_eq!(lab.tracker()?["cells"][0]["note"], note, "{key}");
    }
    Ok(())
}

#[test]
fn the_wheel_moves_towards_later_rows() -> Checked {
    let mut lab = Lab::new()?;
    lab.focus_tracker()?;
    let [x, y, w, h]: [f32; 4] =
        serde_json::from_value(lab.control("note-editor")?["bounds"].clone())?;
    let at = pert_ui::Point::new(x + w / 2., y + h / 2.)?;
    let mut rows = vec![lab.tracker()?["first_row"].as_u64().ok_or("row")?];
    for delta in [40., 0., -40.] {
        let kind = pert_ui::PointerKind::Scroll(pert_ui::Point::new(0., delta)?);
        lab.ui.pointer_input(pert_ui::PointerEvent::new(at, kind))?;
        let mut driver = pert_ui::testing::Driver::new(&mut lab.ui);
        driver.advance(std::time::Duration::from_millis(25))?;
        if delta == 40. {
            let state = lab.tracker()?;
            assert!(state["first_row"].as_u64().ok_or("row")? < 3);
            assert!(state["first_row_y"].as_f64().ok_or("y")? < 23.);
        }
        pert_ui::testing::Driver::new(&mut lab.ui)
            .advance(std::time::Duration::from_millis(100))?;
        rows.push(lab.tracker()?["first_row"].as_u64().ok_or("row")?);
    }
    assert_eq!(rows, [0, 3, 3, 0]);
    Ok(())
}

#[test]
fn the_note_row_keeps_its_height_without_a_note() -> Checked {
    let mut lab = Lab::new()?;
    lab.focus_tracker()?;
    let empty = lab.control("note-editor")?["bounds"].clone();
    lab.control("note-editor-empty-pitch")?;
    lab.input(json!([{"do":"key","key":"ArrowDown","count":4}]))?;
    lab.control("note-editor-note-pitch")?;
    assert_eq!(lab.control("note-editor")?["bounds"], empty);
    Ok(())
}

#[test]
fn a_new_edit_replaces_the_undo_message() -> Checked {
    let mut lab = Lab::new()?;
    lab.focus_tracker()?;
    lab.input(json!([{"do":"key","key":"ArrowDown","count":4},{"do":"key","key":"-"}]))?;
    lab.press("Primary+Z")?;
    assert!(
        lab.control("status")?
            .to_string()
            .contains("Undo completed")
    );
    lab.press("-")?;
    assert!(!lab.control("status")?.to_string().contains("completed"));
    Ok(())
}

#[test]
fn the_timeline_is_listed_with_its_clips() -> Checked {
    let song = crate::app::arrangement_lab().map_err(|e| e.to_string())?;
    let mut lab = Lab::open(song, false)?;
    lab.pick("views", "Arrangement")?;
    let timeline = lab.control("timeline")?;
    let state = &timeline["properties"]["timeline"];
    let track = &state["tracks"][0];
    let x = state["first_bar_x"].as_f64().ok_or("x")? + 10.;
    let y = track["y"].as_f64().ok_or("y")? + 10.;
    assert_eq!(track["clips"], json!([]));
    lab.input(json!([{"do":"click","id":timeline["id"],"at":at(&timeline, x, y)?}]))?;
    let state = lab.control("timeline")?["properties"]["timeline"].clone();
    let clip = &state["tracks"][0]["clips"][0];
    assert_eq!(clip["start_bar"], 1, "{state}");
    assert_eq!(clip["bars"], 1);
    assert_eq!(clip["selected"], true);
    assert_eq!(clip["linked"], false);
    assert_eq!(clip["x"], state["first_bar_x"]);
    assert_eq!(state["tracks"][1]["clips"], json!([]));
    assert_eq!(state["playing_bar"], false);
    Ok(())
}

/// A window system reports modifiers, and knows nothing of simulated ones.
#[test]
fn modifiers_work_after_the_window_system_reported_none() -> Checked {
    let mut lab = Lab::new()?;
    lab.focus_tracker()?;
    let none = pert_ui::Modifiers::default();
    lab.ui.native_modifiers(none)?;
    lab.press("Primary+Shift+P")?;
    lab.control("search")?;
    assert_eq!(lab.ui.keyboard().modifiers(), none);
    Ok(())
}
