//! Naming parts of the song in the strip above the tracks.
use super::*;
use crate::app::{
    arrangement,
    preview::Workspace,
    workspace::{Editor, Visit},
};
use perty_project::{
    authoring::revision::ProjectSnapshot,
    transport::{Section, SectionKind},
};

pub(super) type Checked<T> = Result<T, Box<dyn std::error::Error>>;

pub(super) const BAR: u64 = 3840;

pub(super) fn open(song: crate::song::Song) -> Checked<Lab> {
    let mut lab = Lab::mount(song)?;
    lab.ui.set_viewport(Viewport::new(1920., 1000., 1.)?)?;
    let editor = Editor::Preview(Workspace::Arrangement);
    lab.session.nav.show(&mut lab.ui, editor, Visit::Open)?;
    Driver::new(&mut lab.ui).settle()?;
    Ok(lab)
}

/// The song of the lab after this edit.
pub(super) fn open_edited(
    edit: impl FnOnce(&mut perty_project::document::ProjectCandidate) -> TestResult,
) -> Checked<Lab> {
    let song = arrangement::lab().map_err(app_error)?;
    let mut data = song.core.snapshot().document().candidate();
    edit(&mut data)?;
    open(crate::song::Song::of(data).map_err(app_error)?)
}

pub(super) fn arranged() -> Checked<Lab> {
    let mut lab = open(arrangement::lab().map_err(app_error)?)?;
    toggle_inspector(&mut lab)?;
    Ok(lab)
}

/// Inspector is the first panel of the right edge.
pub(super) fn toggle_inspector(lab: &mut Lab) -> TestResult {
    let panels = (lab.ui.find_descendant(&lab.root, "arrangement-panels")?).ok_or("panels")?;
    let edge = (lab.ui.find_descendant(&panels, "stripe-right")?).ok_or("stripe")?;
    let r = lab.ui.bounds(&edge)?.ok_or("bounds")?;
    Driver::new(&mut lab.ui).click_at(Point::new(r.x() + 12., r.y() + 12.)?)?;
    Driver::new(&mut lab.ui).settle()?;
    Ok(())
}

/// A place in the strip, in bars from the start of the song. Four bars are in view.
fn place(lab: &Lab, bar: f32) -> Checked<Point> {
    below(lab, bar, arrangement::TOP - 10.)
}

/// The same, so far below the top of the timeline.
pub(super) fn below(lab: &Lab, bar: f32, y: f32) -> Checked<Point> {
    let timeline = (lab.ui.find_descendant(&lab.root, "timeline")?).ok_or("timeline")?;
    let r = lab.ui.bounds(&timeline)?.ok_or("bounds")?;
    let x = r.x() + arrangement::LEFT + bar * (r.width() - arrangement::LEFT) / 4.;
    Ok(Point::new(x, r.y() + y)?)
}

fn drag(lab: &mut Lab, from: f32, to: f32) -> TestResult {
    let (from, to) = (place(lab, from)?, place(lab, to)?);
    drag_to(lab, from, to)
}

pub(super) fn drag_to(lab: &mut Lab, from: Point, to: Point) -> TestResult {
    Driver::new(&mut lab.ui).drag(from, to)?;
    Driver::new(&mut lab.ui).settle()?;
    Ok(())
}

fn click(lab: &mut Lab, bar: f32, button: PointerButton) -> TestResult {
    let at = place(lab, bar)?;
    click_at(lab, at, button)
}

pub(super) fn click_at(lab: &mut Lab, at: Point, button: PointerButton) -> TestResult {
    pointer(&mut lab.ui, at, PointerKind::Press(button))?;
    pointer(&mut lab.ui, at, PointerKind::Release(button))?;
    Driver::new(&mut lab.ui).settle()?;
    Ok(())
}

pub(super) fn key(lab: &mut Lab, code: KeyCode) -> TestResult {
    Driver::new(&mut lab.ui).key(code)?;
    Driver::new(&mut lab.ui).settle()?;
    Ok(())
}

fn sections(snapshot: &ProjectSnapshot) -> Vec<Section> {
    snapshot.document().data().transport.sections.clone()
}

/// Where the sections start and end, in bars.
fn spans(lab: &Lab) -> Vec<(u64, u64)> {
    let all = sections(&lab.snapshot());
    (all.iter())
        .map(|s| (s.start.as_u64() / BAR, s.end().as_u64() / BAR))
        .collect()
}

fn inspected(lab: &Lab, section: &Section) -> Checked<bool> {
    let key = format!("section-inspector-{}", section.id.as_u64());
    Ok(lab.ui.find_descendant(&lab.root, &key)?.is_some())
}

pub(super) fn menu_open(lab: &mut Lab, key: &str) -> Checked<bool> {
    let menu = (lab.ui.find_descendant(&lab.root, key)?).ok_or("menu")?;
    let items = Driver::new(&mut lab.ui).exposed_part(&menu, "items")?;
    Ok(ui_pilot::inspect(&lab.ui, &items)?.visible)
}

#[test]
fn sections_are_drawn_moved_resized_and_removed() -> TestResult {
    let mut lab = arranged()?;
    let before = lab.snapshot();
    // A click draws nothing.
    click(&mut lab, 0.5, PointerButton::Primary)?;
    assert_eq!(lab.snapshot().revision(), before.revision());
    drag(&mut lab, 0.5, 1.5)?;
    assert_eq!(spans(&lab), [(0, 2)]);
    // One bar is enough.
    drag(&mut lab, 2.3, 2.7)?;
    // It stops at the first one.
    drag(&mut lab, 3.5, 2.5)?;
    assert_eq!(spans(&lab), [(0, 2), (2, 3), (3, 4)]);
    lab.history(pert_ui::KeyChord::primary('z'))?;
    assert_eq!(spans(&lab), [(0, 2), (2, 3)]);

    let [intro, verse] = &sections(&lab.snapshot())[..] else {
        return Err("two sections".into());
    };
    let kinds = (intro.kind, verse.kind);
    assert_eq!(kinds, (SectionKind::Intro, SectionKind::Verse));
    click(&mut lab, 1., PointerButton::Primary)?;
    assert!(inspected(&lab, intro)?);

    // No room for it there, and then there is.
    let revision = lab.revision();
    drag(&mut lab, 1.5, 2.5)?;
    assert_eq!(lab.revision(), revision);
    drag(&mut lab, 2.5, 3.5)?;
    assert_eq!(spans(&lab), [(0, 2), (3, 4)]);
    drag(&mut lab, 1.99, 2.5)?;
    assert_eq!(spans(&lab), [(0, 3), (3, 4)]);
    drag(&mut lab, 2.99, 0.5)?;
    assert_eq!(spans(&lab), [(0, 1), (3, 4)]);

    // Nothing that is heard has changed.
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

    click(&mut lab, 3.5, PointerButton::Primary)?;
    key(&mut lab, KeyCode::Delete)?;
    assert_eq!(spans(&lab), [(0, 1)]);
    lab.history(pert_ui::KeyChord::primary('z'))?;
    assert_eq!(spans(&lab), [(0, 1), (3, 4)]);
    Ok(())
}

#[test]
fn a_section_has_a_menu_and_the_toolbar_adds_one() -> TestResult {
    let mut lab = arranged()?;
    lab.click("add-section")?;
    lab.click("add-section")?;
    assert_eq!(spans(&lab), [(0, 4), (4, 8)]);
    // The new one is in view, so the strip starts at its first bar.
    let second = sections(&lab.snapshot())[1].clone();
    assert!(inspected(&lab, &second)?);
    assert!(!menu_open(&mut lab, "timeline-menu")?);
    click(&mut lab, 1.5, PointerButton::Secondary)?;
    assert!(menu_open(&mut lab, "timeline-menu")?);
    let menu = (lab.ui.find_descendant(&lab.root, "timeline-menu")?).ok_or("menu")?;
    let mut driver = Driver::new(&mut lab.ui);
    let items = driver.exposed_part(&menu, "items")?;
    driver.click_item(&items, 2)?;
    let types = driver.exposed_part(&menu, "submenu/section-type")?;
    let choices = driver.exposed_part(&types, "items")?;
    driver.click_item(&choices, 3)?;
    driver.settle()?;
    let chorus = sections(&lab.snapshot())[1].clone();
    assert_eq!(chorus.kind, SectionKind::Chorus);
    assert_ne!(chorus.color, second.color);

    // Undoing the edits that made the chosen one leaves nothing chosen.
    lab.history(pert_ui::KeyChord::primary('z'))?;
    lab.history(pert_ui::KeyChord::primary('z'))?;
    assert_eq!(spans(&lab), [(0, 4)]);
    assert!(!inspected(&lab, &second)?);
    Ok(())
}

#[test]
fn a_drag_survives_an_inspector_that_opens_by_itself() -> TestResult {
    let mut lab = arranged()?;
    drag(&mut lab, 0.5, 1.5)?;
    let menu = (lab.ui.find_descendant(&lab.root, "arrangement-panels")?).ok_or("panels")?;
    let menu = (lab.ui.find_descendant(&menu, "inspector-mode")?).ok_or("mode")?;
    let mut driver = Driver::new(&mut lab.ui);
    let trigger = driver.exposed_part(&menu, "trigger")?;
    let items = driver.exposed_part(&menu, "items")?;
    driver.click(&trigger)?;
    driver.click_item(&items, 1)?;
    driver.settle()?;
    toggle_inspector(&mut lab)?;
    let wide = place(&lab, 4.)?;
    drag(&mut lab, 1., 2.)?;
    assert_eq!(spans(&lab), [(1, 3)]);
    assert!(place(&lab, 4.)?.x() < wide.x(), "Inspector opened");
    Ok(())
}

#[test]
fn a_song_without_a_timeline_gets_no_hidden_sections() -> TestResult {
    let mut lab = open_edited(|data| {
        data.tracks.clear();
        Ok(())
    })?;
    lab.click("add-section")?;
    assert_eq!(spans(&lab), []);
    click(&mut lab, 1.5, PointerButton::Secondary)?;
    assert!(
        !menu_open(&mut lab, "timeline-menu")?,
        "No section to have a menu"
    );
    Ok(())
}

#[test]
fn a_section_is_renamed_from_its_menu_and_with_f2() -> TestResult {
    let mut lab = arranged()?;
    drag(&mut lab, 0.5, 1.5)?;
    // Inspector is closed, and opens at the name.
    toggle_inspector(&mut lab)?;
    click(&mut lab, 0.5, PointerButton::Secondary)?;
    let menu = (lab.ui.find_descendant(&lab.root, "timeline-menu")?).ok_or("menu")?;
    let mut driver = Driver::new(&mut lab.ui);
    let items = driver.exposed_part(&menu, "items")?;
    driver.click_item(&items, 1)?;
    driver.settle()?;
    driver.type_text("Opening")?;
    driver.key(KeyCode::Enter)?;
    driver.settle()?;
    assert_eq!(sections(&lab.snapshot())[0].name, "Opening");

    click(&mut lab, 0.5, PointerButton::Primary)?;
    key(&mut lab, KeyCode::F2)?;
    let mut driver = Driver::new(&mut lab.ui);
    driver.chord(pert_ui::KeyChord::primary('a'), KeyCode::KeyA)?;
    driver.type_text("Start")?;
    driver.key(KeyCode::Enter)?;
    driver.settle()?;
    assert_eq!(sections(&lab.snapshot())[0].name, "Start");
    Ok(())
}

#[test]
fn a_list_chooses_shows_and_removes_sections() -> TestResult {
    let mut lab = arranged()?;
    for _ in 0..3 {
        lab.click("add-section")?;
    }
    (lab.session.nav.show(
        &mut lab.ui,
        Editor::Preview(Workspace::Arrangement),
        Visit::Open,
    ))?;
    open_list(&mut lab)?;
    let [first, ..] = &sections(&lab.snapshot())[..] else {
        return Err("sections".into());
    };
    let row = format!("section-{}", first.id.as_u64());
    let row = (lab.ui.find_descendant(&lab.root, &row)?).ok_or("row")?;
    let row = (lab.ui.find_descendant(&row, "choose")?).ok_or("choose")?;
    lab.click("follow-song")?;
    assert_eq!(following(&lab)?, Some(pert_ui::SemanticValue::Bool(true)));
    Driver::new(&mut lab.ui).click(&row)?;
    Driver::new(&mut lab.ui).settle()?;
    assert!(inspected(&lab, first)?);
    // The playhead does not scroll away from it, and its keys work.
    assert_eq!(following(&lab)?, Some(pert_ui::SemanticValue::Bool(false)));
    key(&mut lab, KeyCode::F2)?;
    let mut driver = Driver::new(&mut lab.ui);
    driver.type_text("Opening")?;
    driver.key(KeyCode::Enter)?;
    driver.settle()?;
    assert_eq!(sections(&lab.snapshot())[0].name, "Opening");
    // It is scrolled back into view, where its menu opens.
    click(&mut lab, 1.5, PointerButton::Secondary)?;
    assert!(menu_open(&mut lab, "timeline-menu")?);
    key(&mut lab, KeyCode::Escape)?;
    lab.click("remove-section")?;
    assert_eq!(spans(&lab), [(4, 8), (8, 12)]);
    lab.history(pert_ui::KeyChord::primary('z'))?;
    assert_eq!(spans(&lab), [(0, 4), (4, 8), (8, 12)]);
    Ok(())
}

fn following(lab: &Lab) -> Checked<Option<pert_ui::SemanticValue>> {
    let toggle = (lab.ui.find_descendant(&lab.root, "follow-song")?).ok_or("follow")?;
    let semantics = ui_pilot::inspect(&lab.ui, &toggle)?.details.semantics;
    Ok(semantics.and_then(|semantics| semantics.value))
}

/// The button above that of Instruments, which is the last one.
fn open_list(lab: &mut Lab) -> TestResult {
    let panels = (lab.ui.find_descendant(&lab.root, "arrangement-panels")?).ok_or("panels")?;
    let edge = (lab.ui.find_descendant(&panels, "stripe-left")?).ok_or("stripe")?;
    let r = lab.ui.bounds(&edge)?.ok_or("bounds")?;
    let at = Point::new(r.x() + 12., r.y() + r.height() - 44.)?;
    Driver::new(&mut lab.ui).click_at(at)?;
    Driver::new(&mut lab.ui).settle()?;
    Ok(())
}
