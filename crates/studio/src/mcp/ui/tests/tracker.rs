use super::*;

#[test]
fn inspection_reads_cells_and_changes_nothing() -> Checked {
    let mut lab = Lab::new()?;
    lab.focus_tracker()?;
    let (before, revision) = (lab.ui.inspect(), lab.revision()?);
    let all = lab.inspect(Inspect::default())?;
    assert!(all["matched"].as_u64().ok_or("matched")? > 50);
    let state = lab.tracker()?;
    assert_eq!(
        state["cells"][0],
        json!({"row":4,"voice":1,"note":"A3","velocity":83,"length":720,"offset":0})
    );
    assert_eq!(state["voices"][0]["fields_x"], json!([76, 124, 164, 229]));
    assert_eq!(lab.ui.inspect(), before);
    assert_eq!(lab.revision()?, revision);
    Ok(())
}

#[test]
fn recorded_chord_is_visible_while_held_and_one_undo() -> Checked {
    let mut lab = Lab::new()?;
    let before = lab.revision()?;
    let record = lab.target("note-editor-step-record")?;
    lab.input(&record, json!([{"do":"click"}]))?;
    let editor = lab.focus_tracker()?;
    let held = lab.input(
        &editor,
        json!([
            {"do":"key","code":"KeyZ","press":"down"},
            {"do":"key","code":"KeyC","press":"down"},
            {"do":"key","code":"KeyB","press":"down"},
        ]),
    )?;
    assert_eq!(held["held"], json!(["KeyB", "KeyC", "KeyZ"]));
    assert_eq!(
        lab.revision()?,
        before,
        "nothing is written before the last release"
    );
    let chord = lab.tracker()?["held_chord"].clone();
    assert_eq!(chord.as_array().ok_or("chord")?.len(), 3);
    lab.input(
        &editor,
        json!([
            {"do":"key","code":"KeyZ","press":"up"},
            {"do":"key","code":"KeyC","press":"up"},
            {"do":"key","code":"KeyB","press":"up"},
        ]),
    )?;
    let state = lab.tracker()?;
    let first: Vec<_> = state["cells"]
        .as_array()
        .ok_or("cells")?
        .iter()
        .filter(|cell| cell["row"] == 0)
        .map(|cell| cell["note"].clone())
        .collect();
    assert_eq!(Value::from(first), chord);
    lab.input(
        &editor,
        json!([{"do":"key","code":"KeyZ","with":{"control":true}}]),
    )?;
    let undone = lab.tracker()?;
    assert_eq!(undone["cells"][0]["row"], 4, "{undone}");
    Ok(())
}

/// Swedish `+` and `-` sit elsewhere than on a US keyboard. The key in the US
/// place of equals types something else, and changes nothing.
#[test]
fn minus_and_plus_follow_the_character_on_a_swedish_keyboard() -> Checked {
    let mut lab = Lab::new()?;
    let editor = lab.focus_tracker()?;
    let down: Vec<_> = (0..4)
        .map(|_| json!({"do":"key","code":"ArrowDown"}))
        .collect();
    lab.input(&editor, down.into())?;
    assert_eq!(lab.tracker()?["cells"][0]["note"], "A3");
    for (code, typed, note) in [
        ("Minus", "+", "A♯3"),
        ("Slash", "-", "A3"),
        ("Equal", "´", "A3"),
        ("Slash", "-", "G♯3"),
    ] {
        lab.input(
            &editor,
            json!([{"do":"key","code":code,"base":typed,"logical":typed}]),
        )?;
        assert_eq!(lab.tracker()?["cells"][0]["note"], note, "{code} {typed}");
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
    let editor = lab.target("note-editor")?;
    let down: Vec<_> = (0..4)
        .map(|_| json!({"do":"key","code":"ArrowDown"}))
        .collect();
    lab.input(&editor, down.into())?;
    lab.control("note-editor-note-pitch")?;
    assert_eq!(lab.control("note-editor")?["bounds"], empty);
    Ok(())
}

#[test]
fn a_new_edit_replaces_the_undo_message() -> Checked {
    let mut lab = Lab::new()?;
    let editor = lab.focus_tracker()?;
    let mut steps: Vec<_> = (0..4)
        .map(|_| json!({"do":"key","code":"ArrowDown"}))
        .collect();
    steps.push(json!({"do":"key","code":"Minus"}));
    lab.input(&editor, steps.into())?;
    let undo = json!([{"do":"key","code":"KeyZ","with":{"control":true}}]);
    lab.input(&editor, undo)?;
    assert!(
        lab.control("status")?
            .to_string()
            .contains("Undo completed")
    );
    lab.input(&editor, json!([{"do":"key","code":"Minus"}]))?;
    assert!(!lab.control("status")?.to_string().contains("completed"));
    Ok(())
}

#[test]
fn the_timeline_is_listed_with_its_clips() -> Checked {
    let song = crate::app::arrangement_lab().map_err(|e| e.to_string())?;
    let mut lab = Lab::open(song, false)?;
    let views = lab.control("views")?;
    let tab = views["items"]
        .as_array()
        .and_then(|items| items.iter().find(|item| item["name"] == "Arrangement"))
        .ok_or("Arrangement")?;
    let views = lab.target("views")?;
    lab.input(&views, json!([{"do":"click","at":tab["at"]}]))?;
    let listed = lab.inspect(Inspect {
        name: Some("timeline".into()),
        ..Inspect::default()
    })?;
    assert_eq!(listed["controls"][0]["key"], "timeline", "{listed}");
    let timeline = lab.target("timeline")?;
    let state = lab.control("timeline")?["state"]["timeline"].clone();
    let track = &state["tracks"][0];
    let click = json!([{"do":"click","at":{
        "x": state["first_bar_x"].as_f64().ok_or("x")? + 10.,
        "y": track["y"].as_f64().ok_or("y")? + 10.,
    }}]);
    assert_eq!(track["clips"], json!([]));
    lab.input(&timeline, click)?;
    let state = lab.control("timeline")?["state"]["timeline"].clone();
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
    let editor = lab.focus_tracker()?;
    let none = pert_ui::Modifiers::default();
    lab.ui.native_modifiers(none)?;
    let search = json!([{"do":"key","code":"KeyP","with":{"control":true,"shift":true}}]);
    lab.input(&editor, search)?;
    assert!(lab.target("search").is_ok());
    assert_eq!(lab.ui.keyboard().modifiers(), none);
    Ok(())
}

#[test]
fn an_aborted_modifier_is_not_reported_as_held() -> Checked {
    let mut lab = Lab::new()?;
    let editor = lab.focus_tracker()?;
    let none = pert_ui::Modifiers::default();
    lab.ui.native_modifiers(none)?;
    lab.input(
        &editor,
        json!([{"do":"key","code":"ControlLeft","press":"down"}]),
    )?;
    assert!(lab.ui.keyboard().modifiers().control);
    let (hold, _) = lab.timer.try_recv()?;
    lab.owner.run(&mut lab.ui, Command::Expire(hold));
    assert_eq!(lab.ui.keyboard().modifiers(), none);
    Ok(())
}
