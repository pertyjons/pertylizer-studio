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
        lab.session.close();
        lab.session = admit(&lab.host)?;
        Ok(())
    }),
    ("the window closes its side", |lab| {
        lab.host = offer(&mut lab.ui, &lab.app, HostKind::Headless, &lab.images)?;
        lab.session = admit(&lab.host)?;
        Ok(())
    }),
];

#[test]
fn every_abort_cancels_a_chord_without_writing_it() -> Checked {
    for (name, abort) in ROUTES {
        let mut lab = holding()?;
        let (before, cursor) = (lab.revision()?, lab.tracker()?["cursor"].clone());
        abort(&mut lab)?;
        // pert-ui lets go soon after a session has ended, from a thread of its own.
        let start = Instant::now();
        while lab.ui.keyboard().pressed().count() > 0 {
            assert!(start.elapsed() < Duration::from_secs(5), "{name}");
            lab.ui.flush_windows(lab.ui.now())?;
            std::thread::yield_now();
        }
        assert_eq!(chord(&mut lab)?, 0, "{name}");
        assert_eq!(lab.tracker()?["cursor"], cursor, "{name}");
        assert_eq!(lab.revision()?, before, "{name}");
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
    let steps = json!({"steps":[{"do":"key_up","key":"Z"},{"do":"key_up","key":"C"}]});
    // Asked for, but not yet carried out when the client leaves.
    let mut call = lab.session.call("ui_input", steps);
    lab.session.close();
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

#[test]
fn playback_stops_when_the_client_leaves() -> Checked {
    let song = crate::song::Song::mod_grid_lab().map_err(crate::document::app_error)?;
    let mut lab = Lab::open(song, false)?;
    let left = farewell(&lab.ui, lab.app.clone())?;
    // Without a device. The window renders all the same.
    if lab.control("audio-status")?["value"] == true {
        lab.click("audio-status")?;
    }
    lab.click("play")?;
    let playing = |lab: &Lab| -> Checked<bool> {
        Ok(lab.app.playback()?.is_some_and(|latest| latest.playing))
    };
    let wait = |lab: &mut Lab, wanted: bool, seconds: u64| -> Checked {
        let start = Instant::now();
        while playing(lab)? != wanted {
            assert!(start.elapsed() < Duration::from_secs(seconds), "{wanted}");
            lab.ui.flush_windows(lab.ui.now())?;
            std::thread::sleep(Duration::from_millis(2));
        }
        Ok(())
    };
    wait(&mut lab, true, 20)?;
    leave(lab.session.clone(), left.sender())();
    assert!(lab.session.is_closed());
    // The song is longer than this.
    wait(&mut lab, false, 2)
}

#[test]
fn an_image_is_not_written_once_the_client_has_left() -> Checked {
    let lab = Lab::new()?;
    let server = server::Server::new(lab.session.clone(), lab.images.clone());
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let path = runtime.block_on(server.keep(vec![1; 8]))?;
    assert_eq!(std::fs::read(&path)?, [1; 8]);
    let files =
        || -> Checked<usize> { Ok(std::fs::read_dir(path.parent().ok_or("folder")?)?.count()) };
    let before = files()?;
    lab.session.close();
    let late = runtime.block_on(server.keep(vec![1; 8]));
    assert_eq!(late, Err(ToolError::Closed));
    assert_eq!(files()?, before);
    Ok(())
}
