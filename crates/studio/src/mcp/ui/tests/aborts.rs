use super::*;
use std::cell::Cell;

/// A lab with step recording on and part of a chord held.
fn holding() -> Checked<(Lab, String)> {
    let mut lab = Lab::new()?;
    let record = lab.target("note-editor-step-record")?;
    lab.input(&record, json!([{"do":"click"}]))?;
    let editor = lab.focus_tracker()?;
    lab.input(
        &editor,
        json!([
            {"do":"key","code":"ShiftLeft","press":"down"},
            {"do":"key","code":"ShiftLeft","press":"up"},
            {"do":"key","code":"KeyZ","press":"down"},
            {"do":"key","code":"KeyC","press":"down"},
        ]),
    )?;
    assert_eq!(
        lab.tracker()?["held_chord"]
            .as_array()
            .ok_or("chord")?
            .len(),
        2
    );
    Ok((lab, editor))
}

type Abort = fn(&mut Lab, &str) -> Checked;

const ROUTES: &[(&str, Abort)] = &[
    ("refused request", |lab, editor| {
        let refusal = lab.send(editor, "another", json!([{"do":"move"}]))?;
        assert_eq!(refusal.unwrap_err().code, Code::StaleRevision);
        Ok(())
    }),
    ("unknown key", |lab, editor| {
        let steps = json!([{"do":"key","code":"Nope"}]);
        assert_eq!(lab.refused(editor, steps)?, Code::InvalidRequest);
        Ok(())
    }),
    ("unreadable request", |lab, _| {
        let (reply, answer) = sync_channel(1);
        let command = Command::Unreadable("cause".into(), reply);
        lab.owner.run(&mut lab.ui, command);
        assert_eq!(answer.try_recv()?.unwrap_err().code, Code::InvalidRequest);
        Ok(())
    }),
    ("expiry", |lab, _| {
        let (hold, _) = lab.timer.try_recv()?;
        lab.owner.run(&mut lab.ui, Command::Expire(hold));
        Ok(())
    }),
    ("focus loss", |lab, editor| {
        lab.input(editor, json!([{"do":"blur"}])).map(drop)
    }),
    ("release aimed at another control", |lab, _| {
        let stop = lab.target("stop")?;
        let up = json!([{"do":"key","code":"KeyZ","press":"up"},{"do":"key","code":"KeyC","press":"up"}]);
        assert_eq!(lab.refused(&stop, up)?, Code::TargetUnavailable);
        Ok(())
    }),
    ("lost disconnect", |lab, _| {
        lab.lease.revoke();
        let (reply, answer) = sync_channel(1);
        lab.owner
            .run(&mut lab.ui, Command::Inspect(Inspect::default(), reply));
        assert_eq!(answer.try_recv()?.unwrap_err().code, Code::Unavailable);
        lab.renew()
    }),
    ("disconnect", |lab, _| {
        lab.lease.revoke();
        lab.owner.run(&mut lab.ui, Command::Disconnect);
        lab.renew()
    }),
];

#[test]
fn every_abort_cancels_a_chord_without_writing_it() -> Checked {
    for (name, abort) in ROUTES {
        let (mut lab, editor) = holding()?;
        let (before, cursor) = (lab.revision()?, lab.tracker()?["cursor"].clone());
        abort(&mut lab, &editor)?;
        let state = lab.tracker()?;
        assert_eq!(state["held_chord"], json!([]), "{name}");
        assert_eq!(state["cursor"], cursor, "{name}");
        assert_eq!(lab.revision()?, before, "{name}");
        assert_eq!(lab.ui.keyboard().pressed().count(), 0, "{name}");
        // The person at the window may let go of a key later.
        lab.ui
            .key_input(pert_ui::KeyCode::KeyZ, pert_ui::KeyAction::Release)?;
        lab.ui.flush_windows(lab.ui.now())?;
        assert_eq!(lab.revision()?, before, "{name}");
        // The next chord is whole.
        let editor = lab.focus_tracker()?;
        lab.input(&editor, json!([{"do":"key","code":"KeyX"}]))?;
        assert_ne!(lab.revision()?, before, "{name}");
        assert_eq!(lab.tracker()?["cells"][0]["row"], 0, "{name}");
    }
    Ok(())
}

#[test]
fn an_earlier_timer_leaves_a_later_hold() -> Checked {
    let (mut lab, editor) = holding()?;
    let (first, _) = lab.timer.try_recv()?;
    lab.input(&editor, json!([{"do":"blur"}]))?;
    let editor = lab.focus_tracker()?;
    lab.input(&editor, json!([{"do":"key","code":"KeyV","press":"down"}]))?;
    lab.owner.run(&mut lab.ui, Command::Expire(first));
    assert_eq!(
        lab.tracker()?["held_chord"]
            .as_array()
            .ok_or("chord")?
            .len(),
        1
    );
    let (second, _) = lab.timer.try_recv()?;
    lab.owner.run(&mut lab.ui, Command::Expire(second));
    assert_eq!(lab.tracker()?["held_chord"], json!([]));
    Ok(())
}

#[test]
fn a_revoked_session_changes_nothing() -> Checked {
    let (mut lab, editor) = holding()?;
    let before = lab.revision()?;
    lab.lease.revoke();
    let steps =
        json!([{"do":"key","code":"KeyZ","press":"up"},{"do":"key","code":"KeyC","press":"up"}]);
    let refusal = lab.send(&editor, &before, steps)?.unwrap_err();
    assert_eq!(refusal.code, Code::Unavailable);
    assert_eq!(lab.revision()?, before);
    Ok(())
}

thread_local! {
    static CHECKS: Cell<usize> = const { Cell::new(usize::MAX) };
}

/// Reports a connection that ends after a number of checks.
fn fading() -> bool {
    CHECKS.set(CHECKS.get().saturating_sub(1));
    CHECKS.get() > 0
}

/// The client can leave between any two events of a drag.
#[test]
fn a_drag_cut_anywhere_is_whole_or_absent() -> Checked {
    for checks in 1..40 {
        let mut lab = Lab::new()?;
        let (sender, _timer) = channel();
        // The Piano Roll moves a note only when the drag is released.
        let choice = lab.control("note-editor-editors")?;
        let segments = choice["items"].as_array().ok_or("segments")?;
        let piano = segments
            .iter()
            .find(|s| s["name"] == "Piano Roll")
            .ok_or("Piano Roll")?["at"]
            .clone();
        let target = choice["target"].as_str().ok_or("target")?.to_owned();
        lab.input(&target, json!([{"do":"click","at":piano}]))?;
        let editor = lab.target("note-editor")?;
        let before = lab.revision()?;
        let issued = std::mem::take(&mut lab.owner.issued);
        let app = crate::app::Automation::clone(&lab.owner.app);
        CHECKS.set(checks);
        lab.owner = Owner::new(app, Lease::new(), fading, sender);
        lab.owner.issued = issued;
        let steps = json!([{"do":"drag","from":{"x":300,"y":100},"to":{"x":420,"y":100}}]);
        let reply = lab.send(&editor, &before, steps)?;
        CHECKS.set(usize::MAX);
        if reply.is_ok() {
            assert!(checks > 6, "the drag was never cut");
            return Ok(());
        }
        assert_eq!(lab.revision()?, before, "after {checks} checks");
    }
    Err("the drag never completed".into())
}
