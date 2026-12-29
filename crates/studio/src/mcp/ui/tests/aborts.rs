use super::*;

/// A lab with step recording on and part of a chord held.
fn holding() -> Checked<Lab> {
    let mut lab = Lab::new()?;
    lab.click("note-editor-step-record")?;
    lab.focus_tracker()?;
    lab.input(json!([{"do":"key_down","key":"Z"},{"do":"key_down","key":"C"}]))?;
    assert_eq!(chord(&mut lab)?, 2);
    Ok(lab)
}

fn chord(lab: &mut Lab) -> Checked<usize> {
    let held = lab.tracker()?["held_chord"].clone();
    Ok(held.as_array().ok_or("chord")?.len())
}

type Abort = fn(&mut Lab) -> Checked;

const ROUTES: &[(&str, Abort)] = &[
    ("cancel", |lab| {
        lab.input(json!([{"do":"cancel"}])).map(drop)
    }),
    ("the client leaves", |lab| {
        lab.link.end();
        lab.window.run(&mut lab.ui, Command::Disconnect);
        lab.ui.flush_windows(lab.ui.now())?;
        lab.renew()
    }),
    ("the window closes its side", Lab::renew),
];

#[test]
fn every_abort_cancels_a_chord_without_writing_it() -> Checked {
    for (name, abort) in ROUTES {
        let mut lab = holding()?;
        let (before, cursor) = (lab.revision()?, lab.tracker()?["cursor"].clone());
        abort(&mut lab)?;
        assert_eq!(chord(&mut lab)?, 0, "{name}");
        assert_eq!(lab.tracker()?["cursor"], cursor, "{name}");
        assert_eq!(lab.revision()?, before, "{name}");
        assert_eq!(lab.ui.keyboard().pressed().count(), 0, "{name}");
        // The person at the window may let go of a key later.
        lab.ui
            .key_input(pert_ui::KeyCode::KeyZ, pert_ui::KeyAction::Release)?;
        lab.ui.flush_windows(lab.ui.now())?;
        assert_eq!(lab.revision()?, before, "{name}");
        // The next chord is whole.
        lab.focus_tracker()?;
        lab.press("X")?;
        assert_ne!(lab.revision()?, before, "{name}");
        assert_eq!(lab.tracker()?["cells"][0]["row"], 0, "{name}");
    }
    Ok(())
}

#[test]
fn a_client_that_left_changes_nothing() -> Checked {
    let mut lab = holding()?;
    let before = lab.revision()?;
    let session = lab.link.session().ok_or("session")?;
    let steps = json!({"steps":[{"do":"key_up","key":"Z"},{"do":"key_up","key":"C"}]});
    // Asked for, but not yet carried out when the client leaves.
    let mut call = session.call("ui_input", steps);
    lab.link.end();
    for _ in 0..20 {
        lab.ui.flush_windows(lab.ui.now())?;
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(matches!(call.try_result(), Some(Err(ToolError::Closed))));
    assert_eq!(lab.revision()?, before);
    Ok(())
}

/// A drag that is let go of halfway moves no note, and a whole one does.
#[test]
fn a_drag_is_whole_or_absent() -> Checked {
    for (end, changes) in [("cancel", false), ("release", true)] {
        let mut lab = Lab::new()?;
        lab.pick("note-editor-editors", "Piano Roll")?;
        let editor = lab.control("note-editor")?;
        let before = lab.revision()?;
        lab.input(json!([
            {"do":"press","id":editor["id"],"at":at(&editor, 300., 100.)?},
            {"do":"move","by":[120, 0]},
        ]))?;
        assert_eq!(lab.revision()?, before);
        lab.input(json!([{"do":end}]))?;
        assert_eq!(lab.revision()? != before, changes, "{end}");
    }
    Ok(())
}
