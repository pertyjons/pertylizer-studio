use super::*;

#[test]
fn stale_targets_and_revisions_send_nothing() -> Checked {
    let mut lab = Lab::new()?;
    let editor = lab.focus_tracker()?;
    let down = json!([{"do":"key","code":"ArrowDown"}]);
    let cursor = lab.tracker()?["cursor"].clone();
    for handle in ["", "1-1", "ffffffff-1", &format!("{editor}0")] {
        assert_eq!(
            lab.refused(handle, down.clone())?,
            Code::StaleTarget,
            "{handle}"
        );
    }
    let refusal = lab.send(&editor, "0", down)?.unwrap_err();
    assert_eq!(refusal.code, Code::StaleRevision);
    // The window changed after the inspection.
    lab.ui.set_viewport(Viewport::new(1100., 700., 1.)?)?;
    lab.ui.flush_windows(lab.ui.now())?;
    let click = json!([{"do":"click","at":{"x":80,"y":60}}]);
    assert_eq!(lab.refused(&editor, click)?, Code::StaleTarget);
    assert_eq!(lab.tracker()?["cursor"], cursor);
    Ok(())
}

#[test]
fn keys_need_focus_and_points_need_a_visible_place() -> Checked {
    let mut lab = Lab::new()?;
    let editor = lab.target("note-editor")?;
    let down = json!([{"do":"key","code":"ArrowDown"}]);
    assert_eq!(lab.refused(&editor, down)?, Code::TargetUnavailable);
    for (at, code) in [
        (json!({"x":-5,"y":5}), Code::TargetUnavailable),
        (json!({"x":5000,"y":5}), Code::InvalidRequest),
    ] {
        let click = json!([{"do":"click","at":at}]);
        assert_eq!(lab.refused(&editor, click)?, code);
    }
    Ok(())
}

#[test]
fn impossible_key_orders_are_refused_before_any_event() -> Checked {
    let mut lab = Lab::new()?;
    let editor = lab.focus_tracker()?;
    let cursor = lab.tracker()?["cursor"].clone();
    for last in [
        json!({"do":"key","code":"KeyZ","press":"up"}),
        json!({"do":"key","code":"KeyZ","press":"repeat"}),
        json!({"do":"text","text":"a\nb"}),
        json!({"do":"scroll","dy":1e9}),
        json!({"do":"click","at":{"x":5000,"y":5}}),
        json!({"do":"drag","to":{"x":5,"y":-5000}}),
    ] {
        let steps = json!([{"do":"key","code":"ArrowDown"}, last]);
        assert_eq!(lab.refused(&editor, steps)?, Code::InvalidRequest);
    }
    // Inside the window but outside the target.
    let steps = json!([{"do":"key","code":"ArrowDown"}, {"do":"click","at":{"x":5,"y":-20}}]);
    assert_eq!(lab.refused(&editor, steps)?, Code::TargetUnavailable);
    let long: Vec<_> = (0..65).map(|_| json!({"do":"move"})).collect();
    assert_eq!(lab.refused(&editor, long.into())?, Code::InvalidRequest);
    assert_eq!(lab.refused(&editor, json!([]))?, Code::InvalidRequest);
    assert_eq!(lab.tracker()?["cursor"], cursor);
    Ok(())
}

#[test]
fn an_open_dialog_is_operated_and_covers_the_rest() -> Checked {
    let mut lab = Lab::new()?;
    let editor = lab.focus_tracker()?;
    lab.input(
        &editor,
        json!([{"do":"key","code":"KeyP","with":{"control":true,"shift":true}}]),
    )?;
    let editor = lab.target("note-editor")?;
    let click = json!([{"do":"click","at":{"x":80,"y":60}}]);
    assert_eq!(lab.refused(&editor, click.clone())?, Code::BlockedByDialog);
    let found = lab.inspect(Inspect {
        role: Some("search_input".into()),
        ..Inspect::default()
    })?;
    let search = found["controls"][0]["target"]
        .as_str()
        .ok_or_else(|| found.to_string())?
        .to_owned();
    lab.input(&search, json!([{"do":"text","text":"zoom"}]))?;
    let typed = lab.inspect(Inspect {
        role: Some("search_input".into()),
        ..Inspect::default()
    })?;
    assert_eq!(typed["controls"][0]["value"], "zoom", "{typed}");
    // The first Escape clears the search and the second closes the palette.
    let escape = json!({"do":"key","code":"Escape"});
    lab.input(&search, json!([escape, escape]))?;
    let editor = lab.target("note-editor")?;
    lab.input(&editor, click)?;
    Ok(())
}

#[test]
fn a_press_names_its_receiver() -> Checked {
    let mut lab = Lab::new()?;
    let editor = lab.target("note-editor")?;
    let reply = lab.input(&editor, json!([{"do":"click","at":{"x":80,"y":60}}]))?;
    assert_eq!(reply["pressed"][0]["target"], editor);
    let shown = lab.control("note-editor")?["bounds"].clone();
    assert_eq!(reply["pressed"][0]["bounds"], shown);
    assert!(!lab.ui.profile().enabled);
    Ok(())
}

#[test]
fn an_open_menu_covers_what_a_press_would_not_reach() -> Checked {
    let mut lab = Lab::new()?;
    lab.pick("stripe-right", "Transform")?;
    let editor = lab.target("note-editor")?;
    let far = json!([{"do":"click","at":{"x":80,"y":60}}]);
    lab.input(&editor, far.clone())?;
    let found = lab.inspect(Inspect {
        name: Some("Transform options".into()),
        role: Some("button".into()),
        ..Inspect::default()
    })?;
    let options = found["controls"][0]["target"]
        .as_str()
        .ok_or_else(|| found.to_string())?
        .to_owned();
    let opened = lab.input(&options, json!([{"do":"click"}]))?;
    let menu = opened["focused"]["target"]
        .as_str()
        .ok_or_else(|| opened.to_string())?
        .to_owned();
    let before = lab.inspect(Inspect::default())?;
    let revision = lab.revision()?;
    let refusal = lab.send(&editor, &revision, far.clone())?.unwrap_err();
    assert_eq!(refusal.code, Code::BlockedByDialog);
    assert!(refusal.message.contains("Escape"), "{}", refusal.message);
    // The refusal sent nothing, so the menu is still open.
    assert_eq!(lab.inspect(Inspect::default())?, before);
    lab.input(&menu, json!([{"do":"key","code":"Escape"}]))?;
    let editor = lab.target("note-editor")?;
    lab.input(&editor, far)?;
    Ok(())
}
