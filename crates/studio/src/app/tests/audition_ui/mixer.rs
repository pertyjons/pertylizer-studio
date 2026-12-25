use super::*;
use crate::app::{
    arrangement,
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
    while lab
        .session
        .audition
        .peaks()
        .get()?
        .dbfs()
        .iter()
        .any(Option::is_none)
    {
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
    assert_eq!(lab.session.audition.peaks().get()?.dbfs(), [None, None]);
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
