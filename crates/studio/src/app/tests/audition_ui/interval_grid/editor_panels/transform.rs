use super::*;
use pert_ui::KeyChord;

fn click(lab: &mut Lab, layout: &str, key: &str) -> TestResult {
    let parent = lab.ui.find_descendant(&lab.root, layout)?.ok_or("layout")?;
    let button = lab.ui.find_descendant(&parent, key)?.ok_or("button")?;
    let mut driver = Driver::new(&mut lab.ui);
    driver.click(&button)?;
    driver.settle()?;
    Ok(())
}

fn choose(lab: &mut Lab, layout: &str, index: usize) -> TestResult {
    let menu = lab
        .ui
        .find_descendant(
            &lab.ui.find_descendant(&lab.root, layout)?.ok_or("layout")?,
            "transform-tool",
        )?
        .ok_or("Transform tool")?;
    let mut driver = Driver::new(&mut lab.ui);
    let control = driver.exposed_part(&menu, "control")?;
    let options = driver.exposed_part(&menu, "options")?;
    driver.click(&control)?;
    driver.click_item(&options, index)?;
    driver.settle()?;
    Ok(())
}

fn status(lab: &mut Lab, layout: &str) -> Result<String, Box<dyn std::error::Error>> {
    let id = lab
        .ui
        .find_descendant(
            &lab.ui.find_descendant(&lab.root, layout)?.ok_or("layout")?,
            "transform-status",
        )?
        .ok_or("status")?;
    Ok(Driver::new(&mut lab.ui)
        .semantics(&id)?
        .name
        .unwrap_or_default())
}

#[test]
fn preview_cancel_apply_and_undo_across_workspaces() -> TestResult {
    for (view, layout, key) in [
        (Workspace::Patterns, "patterns-panels", "note-editor"),
        (
            Workspace::Arrangement,
            "arrangement-panels",
            "embedded-roll",
        ),
    ] {
        let mut data = arrangement::lab()
            .map_err(app_error)?
            .core
            .snapshot()
            .document()
            .candidate();
        data.patterns[0].notes[0].legato = true;
        let mut lab = Lab::mount(Song::of(data).map_err(app_error)?)?;
        open(&mut lab, view, key)?;
        let r = panel_bounds(&lab, layout, "stripe-right")?;
        Driver::new(&mut lab.ui).click_at(Point::new(r.x() + 12., r.y() + 48.)?)?;
        Driver::new(&mut lab.ui).settle()?;
        let roll = lab.ui.find_descendant(&lab.root, key)?.ok_or("roll")?;
        lab.ui.focus(&roll)?;
        let mut driver = Driver::new(&mut lab.ui);
        driver.chord(KeyChord::primary('a'), KeyCode::KeyA)?;
        driver.settle()?;
        let before = lab.snapshot();
        choose(&mut lab, layout, 2)?;
        click(&mut lab, layout, "transform-preview")?;
        assert!(
            status(&mut lab, layout)?.contains("4 changed"),
            "{}",
            status(&mut lab, layout)?
        );
        assert_eq!(lab.revision(), before.revision());
        Driver::new(&mut lab.ui).key(KeyCode::Escape)?;
        Driver::new(&mut lab.ui).settle()?;
        assert_eq!(status(&mut lab, layout)?, "Octaves and semitones add up.");
        click(&mut lab, layout, "transform-preview")?;
        let stripe = panel_bounds(&lab, layout, "stripe-right")?;
        for _ in 0..2 {
            let mut driver = Driver::new(&mut lab.ui);
            driver.click_at(Point::new(stripe.x() + 12., stripe.y() + 48.)?)?;
            driver.settle()?;
        }
        assert_eq!(status(&mut lab, layout)?, "Octaves and semitones add up.");
        click(&mut lab, layout, "transform-preview")?;
        let parent = lab.ui.find_descendant(&lab.root, layout)?.ok_or("layout")?;
        let amount = lab
            .ui
            .find_descendant(&parent, "transform-0")?
            .ok_or("semitones")?;
        lab.ui.focus(&amount)?;
        Driver::new(&mut lab.ui).key(KeyCode::ArrowUp)?;
        Driver::new(&mut lab.ui).settle()?;
        assert_eq!(status(&mut lab, layout)?, "Octaves and semitones add up.");
        click(&mut lab, layout, "transform-preview")?;
        click(&mut lab, layout, "transform-apply")?;
        let mut expected = before.document().candidate();
        for n in &mut expected.patterns[0].notes {
            n.pitch = perty_core::midi::MidiNote::new(n.pitch.as_u8() + 2)?;
        }
        assert_eq!(lab.snapshot().document().data(), &expected);
        click(&mut lab, layout, "transform-preview")?;
        lab.ui.focus(&roll)?;
        lab.history(KeyChord::primary('z'))?;
        assert_eq!(lab.snapshot().document(), before.document());
        assert_eq!(status(&mut lab, layout)?, "Octaves and semitones add up.");
    }
    Ok(())
}
