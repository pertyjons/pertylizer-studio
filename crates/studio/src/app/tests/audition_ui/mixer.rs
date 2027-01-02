mod effects;
mod master;
mod mini;
mod readings;
mod returns;
use super::*;
use crate::app::{
    arrangement,
    mixer::strips::StripId,
    preview::Workspace,
    workspace::{Editor, Visit},
};
use perty_project::document::Track;

fn show(lab: &mut Lab, view: Workspace) -> TestResult {
    lab.session
        .nav
        .show(&mut lab.ui, Editor::Preview(view), Visit::Open)?;
    Driver::new(&mut lab.ui).settle()?;
    Ok(())
}

fn drag(lab: &mut Lab, strip: &str, key: &str, cancel: bool) -> TestResult {
    let id = within(&lab.ui, &lab.root, strip, key)?.ok_or("missing mixer control")?;
    let point = lab.ui.bounds(&id)?.ok_or("missing bounds")?.center();
    let before = lab.revision();
    pointer(
        &mut lab.ui,
        point,
        PointerKind::Press(PointerButton::Primary),
    )?;
    for dy in [8., 18., 30.] {
        pointer(&mut lab.ui, point.offset(0., dy)?, PointerKind::Move)?;
    }
    Driver::new(&mut lab.ui).settle()?;
    assert_eq!(before, lab.revision());
    if cancel {
        Driver::new(&mut lab.ui).key(KeyCode::Escape)?;
    }
    pointer(
        &mut lab.ui,
        point.offset(0., 30.)?,
        PointerKind::Release(PointerButton::Primary),
    )?;
    Driver::new(&mut lab.ui).settle()?;
    assert_eq!(before == lab.revision(), cancel, "{strip} {key}");
    Ok(())
}

#[test]
fn mixer_gestures_history_and_export() -> TestResult {
    let mut lab = Lab::mount(arrangement::lab().map_err(app_error)?)?;
    place(&mut lab, 0.5)?;
    let original = lab.snapshot();
    let id = original.document().data().tracks[0].id().as_u64();
    let strip = format!("track-{id}");
    let baseline = arranged_audio(&lab).map_err(app_error)?;
    assert!(samples(&baseline).any(|s| s != 0.));
    lab.click("loop-song")?;
    lab.click("play")?;
    lab.wait("Playing arrangement")?;
    show(&mut lab, Workspace::Mixer)?;
    let deadline = Instant::now() + Duration::from_secs(5);
    let levels = lab.session.audition.meters();
    while !levels.get()?.is_some_and(|window| {
        let master = window.levels().master;
        (master.sides().iter()).all(|side| side.is_some_and(|peak| peak.as_f32() > 0.))
    }) {
        assert!(Instant::now() < deadline, "no stereo signal");
        std::thread::sleep(Duration::from_millis(10));
        Driver::new(&mut lab.ui).settle()?;
    }
    drag(&mut lab, &strip, "pan", true)?;
    drag(&mut lab, &strip, "volume", false)?;
    lab.wait("applied")?;
    assert!(lab.session.audition.playing_arrangement());
    let adjusted = lab.snapshot();
    let Track::Instrument(first) = &adjusted.document().data().tracks[0] else {
        panic!()
    };
    assert!(first.mix.volume.as_normalized().as_f32() < 0.5);
    assert!(samples(&baseline).ne(samples(&arranged_audio(&lab).map_err(app_error)?)));
    lab.history(pert_ui::KeyChord::primary('z'))?;
    assert_eq!(original.document().data(), lab.snapshot().document().data());
    drag(&mut lab, &strip, "pan", false)?;
    drag(&mut lab, "master", "volume", false)?;
    lab.click("stop")?;
    assert!(levels.get()?.is_none());
    lab.click(&format!("mute-{id}"))?;
    let muted = arranged_audio(&lab).map_err(app_error)?;
    assert!(samples(&muted).all(|s| s == 0.));
    Ok(())
}

#[test]
fn mixer_solo_restores_mutes_and_tracks_follow_history() -> TestResult {
    let mut lab = Lab::mount(arrangement::lab().map_err(app_error)?)?;
    show(&mut lab, Workspace::Mixer)?;
    let first = lab.snapshot().document().data().tracks[0].id().as_u64();
    lab.click(&format!("mute-{first}"))?;
    let muted = lab.snapshot();
    let key = format!("solo-{first}");
    lab.click(&key)?;
    let solo = lab.snapshot();
    assert!(
        lab.commands
            .console
            .entries()?
            .iter()
            .any(|entry| entry.level == crate::console::Level::Warning
                && entry.message.contains("Solo changes project mutes"))
    );
    for t in &solo.document().data().tracks {
        if let Track::Instrument(i) = t {
            assert_eq!(i.mix.mute, i.id.as_u64() != first);
        }
    }
    lab.click(&key)?;
    assert_eq!(muted.document().data(), lab.snapshot().document().data());
    lab.history(pert_ui::KeyChord::primary('z'))?;
    assert_eq!(solo.document().data(), lab.snapshot().document().data());
    show(&mut lab, Workspace::Arrangement)?;
    lab.click("add-track")?;
    let new = lab
        .snapshot()
        .document()
        .data()
        .tracks
        .last()
        .ok_or("track")?
        .id();
    show(&mut lab, Workspace::Mixer)?;
    let button = format!("mute-{}", new.as_u64());
    assert!(lab.ui.find_descendant(&lab.root, &button)?.is_some());
    lab.history(pert_ui::KeyChord::primary('z'))?;
    assert!(lab.ui.find_descendant(&lab.root, &button)?.is_none());
    Ok(())
}

fn place(lab: &mut Lab, row: f32) -> TestResult {
    show(lab, Workspace::Arrangement)?;
    let id = lab
        .ui
        .find_descendant(&lab.root, "timeline")?
        .ok_or("timeline")?;
    let rect = lab.ui.bounds(&id)?.ok_or("timeline bounds")?;
    let point = Point::new(
        rect.x() + arrangement::LEFT + 10.,
        rect.y() + arrangement::TOP + row * (rect.height() - arrangement::TOP) / 2.,
    )?;
    for kind in [
        PointerKind::Press(PointerButton::Primary),
        PointerKind::Release(PointerButton::Primary),
    ] {
        pointer(&mut lab.ui, point, kind)?;
    }
    Driver::new(&mut lab.ui).settle()?;
    Ok(())
}

#[test]
fn mixer_two_tracks_balance_in_wav() -> TestResult {
    let mut lab = Lab::mount(arrangement::lab().map_err(app_error)?)?;
    place(&mut lab, 0.5)?;
    let saw = arranged_audio(&lab).map_err(app_error)?;
    place(&mut lab, 1.5)?;
    let both = arranged_audio(&lab).map_err(app_error)?;
    assert!(samples(&saw).ne(samples(&both)));
    show(&mut lab, Workspace::Mixer)?;
    let snap = lab.snapshot();
    let first = snap.document().data().tracks[0].id().as_u64();
    let second = snap.document().data().tracks[1].id().as_u64();
    lab.click(&format!("solo-{first}"))?;
    // Summing a muted second track can change the sign of a silent sample.
    // Require exact numerical equality for every sample, with no tolerance.
    let isolated = arranged_audio(&lab).map_err(app_error)?;
    assert!(samples(&saw).eq(samples(&isolated)));
    lab.click(&format!("solo-{second}"))?;
    let sine = arranged_audio(&lab).map_err(app_error)?;
    assert!(samples(&saw).ne(samples(&sine)));
    assert!(samples(&sine).any(|s| s != 0.));
    lab.click(&format!("solo-{second}"))?;
    assert!(both == arranged_audio(&lab).map_err(app_error)?);
    Ok(())
}

fn samples(pcm: &[u8]) -> impl Iterator<Item = f32> + '_ {
    let (words, tail) = pcm.as_chunks::<4>();
    assert!(tail.is_empty());
    words.iter().copied().map(f32::from_le_bytes)
}

/// The track list, the strips and the inspector agree on one selected track.
#[test]
fn mixer_panels_follow_the_selected_track() -> TestResult {
    let mut lab = Lab::mount(arrangement::lab().map_err(app_error)?)?;
    // Too narrow for the strips beside the panels.
    lab.ui.set_viewport(Viewport::new(900., 820., 1.)?)?;
    show(&mut lab, Workspace::Mixer)?;
    let ids: Vec<_> = (lab.snapshot().document().data().tracks.iter())
        .filter(|track| matches!(track, Track::Instrument(_)))
        .map(Track::id)
        .collect();
    let (first, last) = (ids[0], *ids.last().ok_or("track")?);
    assert_ne!(first, last);
    let selected = lab.session.nav.objects.strip()?;
    let mix = lab.ui.find_descendant(&lab.root, "mix")?.ok_or("mix")?;
    let press = |lab: &mut Lab, key: String| -> TestResult {
        let id = lab.ui.find_descendant(&mix, &key)?.ok_or(key)?;
        let mut driver = Driver::new(&mut lab.ui);
        driver.click(&id)?;
        driver.settle()?;
        Ok(())
    };
    let seen = |lab: &Lab,
                id: perty_project::identity::TrackId|
     -> Result<bool, Box<dyn std::error::Error>> {
        let area = lab
            .ui
            .find_descendant(&mix, "mix-scroll")?
            .ok_or("strips")?;
        let area = lab.ui.bounds(&area)?.ok_or("area")?;
        let strip = lab
            .ui
            .find_descendant(&mix, &format!("track-{}", id.as_u64()))?;
        let strip = lab
            .ui
            .bounds(&strip.ok_or("strip")?)?
            .ok_or("strip bounds")?;
        Ok(strip.x() >= area.x() - 1. && strip.x() + strip.width() <= area.x() + area.width() + 1.)
    };

    let before = lab.revision();
    press(&mut lab, format!("mixer-track-{}", last.as_u64()))?;
    assert_eq!(selected.get()?, Some(StripId::Track(last)));
    assert!(seen(&lab, last)?);
    press(&mut lab, format!("mixer-track-{}", first.as_u64()))?;
    assert!(seen(&lab, first)?);
    assert_eq!(before, lab.revision(), "selecting is no edit");

    // A strip selects its track, by its name and by a control.
    press(&mut lab, format!("mixer-track-{}", last.as_u64()))?;
    let strip = lab
        .ui
        .find_descendant(&mix, &format!("track-{}", last.as_u64()))?;
    let name = (lab.ui.find_descendant(&strip.ok_or("strip")?, "number")?).ok_or("number")?;
    press(&mut lab, format!("mixer-track-{}", first.as_u64()))?;
    lab.ui.set_viewport(Viewport::new(1920., 820., 1.)?)?;
    Driver::new(&mut lab.ui).settle()?;
    Driver::new(&mut lab.ui).click(&name)?;
    Driver::new(&mut lab.ui).settle()?;
    assert_eq!(selected.get()?, Some(StripId::Track(last)));
    press(&mut lab, format!("mute-{}", first.as_u64()))?;
    assert_eq!(selected.get()?, Some(StripId::Track(first)));

    // The inspector edits the same track as the strip.
    let stripe = lab
        .ui
        .find_descendant(&mix, "stripe-right")?
        .ok_or("stripe")?;
    let bounds = lab.ui.bounds(&stripe)?.ok_or("stripe bounds")?;
    Driver::new(&mut lab.ui).click_at(Point::new(bounds.x() + 12., bounds.y() + 12.)?)?;
    Driver::new(&mut lab.ui).settle()?;
    let shown = |lab: &Lab, id: perty_project::identity::TrackId| {
        lab.ui
            .find_descendant(&mix, &format!("track-inspector-{}", id.as_u64()))
            .map(|found| found.is_some())
    };
    assert!(shown(&lab, first)?);
    press(&mut lab, format!("mixer-track-{}", last.as_u64()))?;
    assert!(shown(&lab, last)? && !shown(&lab, first)?);
    Ok(())
}
