use super::*;

fn toggle(lab: &mut Lab) -> TestResult {
    let stripe = within(&lab.ui, &lab.root, "arrange", "stripe-bottom")?.ok_or("bottom")?;
    let _shown = lab.ui.reveal(&stripe)?;
    Driver::new(&mut lab.ui).settle()?;
    let mut driver = Driver::new(&mut lab.ui);
    let [x, y, w, h] = driver
        .semantics(&stripe)?
        .items
        .into_iter()
        .find(|item| item.name.as_deref() == Some("Mini Mixer"))
        .and_then(|item| item.bounds)
        .ok_or("mini toggle")?;
    driver.click_at(pert_ui::Rect::new(x, y, w, h)?.center())?;
    driver.settle()?;
    Ok(())
}

#[test]
fn mini_and_full_mixer_share_edits_and_focus() -> TestResult {
    let mut lab = Lab::mount(arrangement::lab().map_err(app_error)?)?;
    place(&mut lab, 0.5)?;
    let original = lab.snapshot();
    let data = original.document().data();
    let id = StripId::Track(data.tracks[0].id());
    let Track::Instrument(other) = &data.tracks[1] else {
        return Err("track".into());
    };
    let strip = format!("mini-{}", id.key());
    let mute = format!("mute-{}", id.number());
    let undo = pert_ui::KeyChord::primary('z');
    let selected = lab.session.nav.objects.strip()?;
    show(&mut lab, Workspace::Arrangement)?;
    toggle(&mut lab)?;
    assert_eq!(original.revision(), lab.revision());
    drag(&mut lab, &strip, "pan", true)?;
    drag(&mut lab, &strip, "volume", false)?;
    assert_eq!(selected.get()?, Some(id));
    lab.history(undo)?;
    assert_eq!(original.document(), lab.snapshot().document());
    lab.click(&format!("mini-{mute}"))?;
    let muted = lab.snapshot();
    let pcm = arranged_audio(&lab).map_err(app_error)?;
    assert!(samples(&pcm).all(|s| s == 0.));
    toggle(&mut lab)?;
    assert_eq!(muted.revision(), lab.revision());
    show(&mut lab, Workspace::Mixer)?;
    assert_eq!(selected.get()?, Some(id));
    lab.history(undo)?;
    lab.click(&mute)?;
    assert_eq!(muted.document(), lab.snapshot().document());
    assert!(samples(&pcm).eq(samples(&arranged_audio(&lab).map_err(app_error)?)));
    lab.history(undo)?;
    show(&mut lab, Workspace::Arrangement)?;
    toggle(&mut lab)?;
    drag(&mut lab, "mini-master", "volume", false)?;
    assert!(lab.session.nav.objects.master_selected()?.get()?);
    lab.history(undo)?;
    let patch = within(
        &lab.ui,
        &lab.root,
        &format!("mini-track-{}", other.id.as_u64()),
        "open-patch",
    )?
    .ok_or("patch button")?;
    let _shown = lab.ui.reveal(&patch)?;
    let mut driver = Driver::new(&mut lab.ui);
    driver.settle()?;
    driver.click(&patch)?;
    driver.settle()?;
    assert_eq!(
        lab.session
            .instruments
            .resolve(lab.session.projection.active.get()?.as_deref()),
        other.instrument
    );
    assert_eq!(original.document(), lab.snapshot().document());
    Ok(())
}

#[test]
fn mini_send_commits_once_and_refuses_both_shared_members() -> TestResult {
    use perty_project::{
        authoring::operations::{ProjectOperation, TrackEdit},
        document::TrackSendBinding,
        sampling::UnitValue,
    };
    let mut song = arrangement::lab().map_err(app_error)?;
    let snapshot = song.core.snapshot();
    let [Track::Instrument(first), Track::Instrument(second)] =
        &snapshot.document().data().tracks[..]
    else {
        return Err("tracks".into());
    };
    let track = StripId::Track(first.id);
    let other = StripId::Track(second.id);
    song.apply(crate::app::mixer::returns::draft(&snapshot, None).map_err(app_error)?)
        .map_err(app_error)?;
    let bus = song.core.snapshot().document().data().returns[0].id;
    let sends = vec![TrackSendBinding {
        target: bus,
        enabled: true,
        pre_fader: false,
        level: UnitValue::try_from(0.5)?,
    }];
    song.apply(track.set_sends(sends.clone()))
        .map_err(app_error)?;
    let mut lab = Lab::mount(song)?;
    place(&mut lab, 0.5)?;
    let before = lab.snapshot();
    let placement = lab.session.nav.objects.placement()?.get()?;
    let selected = lab.session.nav.objects.track().get()?;
    toggle(&mut lab)?;
    let chosen = lab.session.nav.objects.strip()?;
    drag(&mut lab, &format!("mini-{}", other.key()), "pan", true)?;
    assert_eq!(chosen.get()?, Some(other));
    assert_eq!(lab.session.nav.objects.placement()?.get()?, placement);
    assert_eq!(lab.session.nav.objects.track().get()?, selected);
    let address = format!("mini-send-{}", bus.as_u64());
    let knob = within(&lab.ui, &lab.root, &address, "send-level")?.ok_or("send")?;
    let _shown = lab.ui.reveal(&knob)?;
    Driver::new(&mut lab.ui).settle()?;
    drag(&mut lab, &address, "send-level", true)?;
    drag(&mut lab, &address, "send-level", false)?;
    assert_eq!(chosen.get()?, Some(track));
    assert_eq!(lab.session.nav.objects.placement()?.get()?, placement);
    assert_eq!(lab.session.nav.objects.track().get()?, selected);
    assert!(
        track.sends(&lab.snapshot()).map_err(app_error)?[0]
            .level
            .as_normalized()
            .as_f32()
            < 0.5
    );
    lab.history(pert_ui::KeyChord::primary('z'))?;
    assert_eq!(before.document(), lab.snapshot().document());
    let owner = lab.session.owner.clone();
    owner
        .borrow_mut()
        .apply(other.set_sends(sends))
        .map_err(app_error)?;
    owner
        .borrow_mut()
        .apply(ProjectOperation::Track(TrackEdit::BindInstrument {
            track: second.id,
            instrument: first.instrument,
        }))
        .map_err(app_error)?;
    Driver::new(&mut lab.ui).settle()?;
    for id in [track, other] {
        let strip = format!("mini-{}", id.key());
        assert!(within(&lab.ui, &lab.root, &strip, "shared-send")?.is_some());
        assert!(within(&lab.ui, &lab.root, &strip, "send-level")?.is_none());
    }
    Ok(())
}

#[test]
fn reopened_order_keeps_meter_identity_across_editors() -> TestResult {
    use perty_render::owned_patch::jobs::ObservationTarget;
    let mut setup = Lab::mount(arrangement::lab().map_err(app_error)?)?;
    place(&mut setup, 0.5)?;
    let mut candidate = setup.snapshot().document().candidate();
    let sounding = candidate.tracks[0].id();
    candidate.tracks.reverse();
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("reversed.ptz.zip");
    let reversed = Song::of(candidate).map_err(app_error)?;
    crate::audition_tests::save_fixture(&reversed.core.snapshot(), &path).map_err(app_error)?;
    let mut lab = Lab::mount(Song::open_native(&path).map_err(app_error)?)?;
    assert_eq!(lab.snapshot().document().data().tracks[1].id(), sounding);
    show(&mut lab, Workspace::Arrangement)?;
    lab.click("loop-song")?;
    lab.click("play")?;
    lab.wait("Playing arrangement")?;
    let before = lab.revision();
    toggle(&mut lab)?;
    let levels = lab.session.audition.meters();
    let target = ObservationTarget::TrackChannel { track: sounding };
    let strip = StripId::Track(sounding).key();
    for (view, key) in [
        (Workspace::Arrangement, format!("mini-{strip}")),
        (Workspace::Mixer, strip),
    ] {
        show(&mut lab, view)?;
        let meter = within(&lab.ui, &lab.root, &key, "peak-L")?.ok_or("missing meter")?;
        let _visible = lab.ui.reveal(&meter)?;
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            Driver::new(&mut lab.ui).settle()?;
            if let Some(window) = levels.get()?
                && let Some(peak) = window.sources.get(&target).and_then(|r| r.peak.sides()[0])
                && peak.as_f32() > 0.
            {
                let name = Driver::new(&mut lab.ui)
                    .semantics(&meter)?
                    .name
                    .ok_or("reading")?;
                assert_eq!(name, format!("L  {:.1}", 20. * peak.as_f32().log10()));
                break;
            }
            assert!(Instant::now() < deadline, "no peak");
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    assert!(lab.session.audition.playing_arrangement());
    assert_eq!(lab.revision(), before);
    lab.click("stop")?;
    assert!(levels.get()?.is_none());
    Ok(())
}
