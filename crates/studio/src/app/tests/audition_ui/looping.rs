//! Looping a part of the song from the strip under the bar numbers.
use super::{
    sections::{BAR, Checked, arranged, below, click_at, drag_to, key, menu_open},
    *,
};
use crate::app::arrangement;
use perty_project::transport::TransportLoop;

/// A place in the strip, in bars from the start of the song. Four are in view.
fn place(lab: &Lab, bar: f32) -> Checked<Point> {
    below(lab, bar, crate::components::interval::HEADER + 6.)
}

fn drag(lab: &mut Lab, from: f32, to: f32) -> TestResult {
    let (from, to) = (place(lab, from)?, place(lab, to)?);
    drag_to(lab, from, to)
}

fn click(lab: &mut Lab, bar: f32, button: PointerButton) -> TestResult {
    let at = place(lab, bar)?;
    click_at(lab, at, button)
}

/// Where the loop starts and ends, in bars, and whether it is on.
fn looped(lab: &Lab) -> Option<(u64, u64, bool)> {
    let region = lab.snapshot().document().data().transport.loop_region;
    region.map(
        |TransportLoop {
             start,
             end,
             enabled,
         }| { (start.as_u64() / BAR, end.as_u64() / BAR, enabled) },
    )
}

fn choose(lab: &mut Lab, menu: &str, item: usize) -> TestResult {
    assert!(menu_open(lab, menu)?);
    let menu = (lab.ui.find_descendant(&lab.root, menu)?).ok_or("menu")?;
    let mut driver = Driver::new(&mut lab.ui);
    let items = driver.exposed_part(&menu, "items")?;
    driver.click_item(&items, item)?;
    driver.settle()?;
    Ok(())
}

#[test]
fn a_loop_is_drawn_moved_resized_and_switched() -> TestResult {
    let mut lab = arranged()?;
    let before = lab.snapshot();
    click(&mut lab, 0.5, PointerButton::Primary)?;
    click(&mut lab, 0.5, PointerButton::Secondary)?;
    assert!(!menu_open(&mut lab, "loop-menu")?);
    assert_eq!(lab.revision(), before.revision());

    drag(&mut lab, 0.5, 1.5)?;
    assert_eq!(looped(&lab), Some((0, 2, true)));
    // Nothing else that is heard has changed.
    let after = lab.snapshot();
    let settings = perty_render::owned_patch::jobs::settings::only_settings_differ;
    assert!(settings(&before, &after));
    let data = after.document().data();
    let (pattern, instrument) = (data.patterns[0].id, data.instruments[0].id);
    assert_eq!(
        perty_render::owned_patch::jobs::classify_pattern_update(
            &before, &after, pattern, instrument
        ),
        perty_render::owned_patch::jobs::PatternUpdateClassification::EditorOnly
    );

    drag(&mut lab, 1., 2.)?;
    assert_eq!(looped(&lab), Some((1, 3, true)));
    drag(&mut lab, 2.99, 3.5)?;
    assert_eq!(looped(&lab), Some((1, 4, true)));
    drag(&mut lab, 1.005, 2.5)?;
    assert_eq!(looped(&lab), Some((2, 4, true)));
    click(&mut lab, 3., PointerButton::Primary)?;
    assert_eq!(looped(&lab), Some((2, 4, false)));
    // Another one takes its place, and is on.
    drag(&mut lab, 1.3, 1.6)?;
    assert_eq!(looped(&lab), Some((1, 2, true)));
    lab.history(pert_ui::KeyChord::primary('z'))?;
    assert_eq!(looped(&lab), Some((2, 4, false)));

    // Escape changes nothing.
    let (from, to) = (place(&lab, 0.5)?, place(&lab, 1.5)?);
    pointer(
        &mut lab.ui,
        from,
        PointerKind::Press(PointerButton::Primary),
    )?;
    pointer(&mut lab.ui, to, PointerKind::Move)?;
    key(&mut lab, KeyCode::Escape)?;
    pointer(
        &mut lab.ui,
        to,
        PointerKind::Release(PointerButton::Primary),
    )?;
    assert_eq!(looped(&lab), Some((2, 4, false)));

    click(&mut lab, 3., PointerButton::Secondary)?;
    choose(&mut lab, "loop-menu", 0)?;
    assert_eq!(looped(&lab), Some((2, 4, true)));
    click(&mut lab, 3., PointerButton::Secondary)?;
    choose(&mut lab, "loop-menu", 1)?;
    assert_eq!(looped(&lab), None);
    Ok(())
}

#[test]
fn a_section_is_looped_from_its_menu_while_the_song_plays() -> TestResult {
    let mut lab = arranged()?;
    let strip = arrangement::TOP - 10.;
    let (from, to) = (below(&lab, 1.2, strip)?, below(&lab, 1.8, strip)?);
    drag_to(&mut lab, from, to)?;
    for bar in [0.5, 1.5, 2.5] {
        let clip = below(&lab, bar, arrangement::TOP + 12.)?;
        click_at(&mut lab, clip, PointerButton::Primary)?;
    }
    lab.click("play")?;
    lab.wait("Playing arrangement")?;
    click_at(&mut lab, from, PointerButton::Secondary)?;
    choose(&mut lab, "timeline-menu", 3)?;
    assert_eq!(looped(&lab), Some((1, 2, true)));
    // The song goes on, turns at the end of the section and stays there.
    let position = lab.session.audition.position();
    let until = Instant::now() + Duration::from_secs(10);
    let mut previous = 0;
    loop {
        Driver::new(&mut lab.ui).settle()?;
        let at = position.get()?.ok_or("The song ended")?.as_u64();
        assert!(at <= 2 * BAR);
        if at < previous {
            assert!(at >= BAR, "{at}");
            break;
        }
        previous = at;
        assert!(Instant::now() < until, "playback did not turn");
        std::thread::sleep(Duration::from_millis(10));
    }
    // It ends when nothing is looped.
    lab.history(pert_ui::KeyChord::primary('z'))?;
    assert_eq!(looped(&lab), None);
    lab.wait("Arrangement finished")?;
    Ok(())
}
