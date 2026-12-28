//! Adding a return, sending to it and removing it again, by hand.
use super::*;
use perty_project::document::ReturnBus;

pub(super) fn within_mix(lab: &Lab, key: &str) -> Result<WidgetId, Box<dyn std::error::Error>> {
    // The inspector has a page called "mix" as well, so start from the editor's tab.
    let views = (lab.ui.find_descendant(&lab.root, "views")?).ok_or("views")?;
    let mix = lab.ui.find(&views, &["mixer"])?.ok_or("mixer")?;
    (lab.ui.find_descendant(&mix, key)?).ok_or_else(|| format!("missing {key}").into())
}

pub(super) fn press(lab: &mut Lab, key: &str) -> TestResult {
    let id = within_mix(lab, key)?;
    let mut driver = Driver::new(&mut lab.ui);
    driver.click(&id)?;
    driver.settle()?;
    Ok(())
}

pub(super) fn pick(lab: &mut Lab, menu: &str, index: usize) -> TestResult {
    let menu = within_mix(lab, menu)?;
    let mut driver = Driver::new(&mut lab.ui);
    let trigger = driver.exposed_part(&menu, "trigger")?;
    let items = driver.exposed_part(&menu, "items")?;
    driver.click(&trigger)?;
    driver.click_item(&items, index)?;
    driver.settle()?;
    Ok(())
}

/// Opens or closes the inspector by its edge button.
pub(super) fn inspector(lab: &mut Lab) -> TestResult {
    let stripe = within_mix(lab, "stripe-right")?;
    let bounds = lab.ui.bounds(&stripe)?.ok_or("stripe bounds")?;
    Driver::new(&mut lab.ui).click_at(Point::new(bounds.x() + 12., bounds.y() + 12.)?)?;
    Driver::new(&mut lab.ui).settle()?;
    Ok(())
}

pub(super) fn page(lab: &mut Lab, key: &str) -> TestResult {
    let tabs = within_mix(lab, "music-tabs")?;
    lab.ui.reveal_child(&tabs, key)?;
    Driver::new(&mut lab.ui).settle()?;
    Ok(())
}

pub(super) fn buses(lab: &Lab) -> Vec<ReturnBus> {
    lab.snapshot().document().data().returns.clone()
}

fn difference(a: &[u8], b: &[u8]) -> f32 {
    (samples(a).zip(samples(b))).fold(0., |most, (a, b)| most.max((a - b).abs()))
}

#[test]
fn a_track_sends_to_a_new_return_until_the_return_is_removed() -> TestResult {
    let dir = tempfile::tempdir()?;
    let mut lab = Lab::mount_at(
        arrangement::lab().map_err(app_error)?,
        Some(dir.path().join("mix.ptz.zip")),
    )?;
    lab.ui.set_viewport(Viewport::new(1920., 1000., 1.)?)?;
    place(&mut lab, 0.5)?;
    let dry = arranged_audio(&lab).map_err(app_error)?;
    show(&mut lab, Workspace::Mixer)?;
    let empty = lab.snapshot();
    let track = StripId::Track(empty.document().data().tracks[0].id());

    pick(&mut lab, "add-return", 0)?;
    let [bus] = &buses(&lab)[..] else {
        return Err("one return".into());
    };
    let strip = StripId::Return(bus.id);
    assert_eq!(bus.metadata.name, "Reverb");
    let selected = lab.session.nav.objects.strip()?;
    assert_eq!(selected.get()?, Some(strip), "a new return is selected");
    let _shown = within_mix(&lab, &strip.key())?;
    let unused = arranged_audio(&lab).map_err(app_error)?;
    assert!(difference(&dry, &unused) < 1e-4, "nothing sends to it yet");

    // Send the track to it from the inspector.
    press(&mut lab, &format!("mixer-{}", track.key()))?;
    let stripe = within_mix(&lab, "stripe-right")?;
    let bounds = lab.ui.bounds(&stripe)?.ok_or("stripe bounds")?;
    Driver::new(&mut lab.ui).click_at(Point::new(bounds.x() + 12., bounds.y() + 12.)?)?;
    Driver::new(&mut lab.ui).settle()?;
    page(&mut lab, "routing")?;
    pick(&mut lab, "add-send", 0)?;
    let sends = track.sends(&lab.snapshot()).map_err(app_error)?;
    assert_eq!(sends.len(), 1);
    assert!(sends[0].target == bus.id && sends[0].enabled && !sends[0].pre_fader);
    let address = format!("send-{}", bus.id.as_u64());
    interrupted_drag(&mut lab, track, &address)?;
    let before = lab.snapshot();
    drag(&mut lab, &address, "send-level", true)?;
    drag(&mut lab, &address, "send-level", false)?;
    let changed = lab.snapshot();
    assert!(
        track.sends(&changed).map_err(app_error)?[0]
            .level
            .as_normalized()
            .as_f32()
            < 0.5
    );
    lab.history(pert_ui::KeyChord::primary('z'))?;
    assert_eq!(before.document().data(), lab.snapshot().document().data());
    lab.history(pert_ui::KeyChord::primary('z').shifted())?;
    assert_eq!(changed.document().data(), lab.snapshot().document().data());
    press(&mut lab, "select-master")?;
    let _master = within_mix(&lab, "master-inspector")?;
    pick(&mut lab, "inspector-mode", 2)?;
    press(&mut lab, &format!("mixer-{}", track.key()))?;
    let _pinned = within_mix(&lab, "master-inspector")?;
    pick(&mut lab, "inspector-mode", 1)?;
    Driver::new(&mut lab.ui).click_at(Point::new(bounds.x() + 12., bounds.y() + 12.)?)?;
    Driver::new(&mut lab.ui).settle()?;
    press(&mut lab, "select-master")?;
    let _auto = within_mix(&lab, "master-inspector")?;
    pick(&mut lab, "inspector-mode", 0)?;
    press(&mut lab, &format!("mixer-{}", track.key()))?;
    page(&mut lab, "routing")?;
    let wet = arranged_audio(&lab).map_err(app_error)?;
    assert!(difference(&dry, &wet) > 1e-3, "the reverb is heard");
    let _keyboard_still_plays = lab.audio()?;
    let _none_left = within_mix(&lab, "no-returns")?;

    // The strip of the return shapes only the reverb.
    let mute = format!("mute-{}", strip.number());
    press(&mut lab, &mute)?;
    assert!(difference(&dry, &arranged_audio(&lab).map_err(app_error)?) < 1e-4);
    press(&mut lab, &mute)?;
    lab.click("loop-song")?;
    lab.click("play")?;
    lab.wait("Playing arrangement")?;
    drag(&mut lab, &strip.key(), "volume", true)?;
    drag(&mut lab, &strip.key(), "volume", false)?;
    lab.wait("applied")?;
    assert!(lab.session.audition.playing_arrangement());
    lab.click("stop")?;
    assert!(buses(&lab)[0].mix.volume.as_normalized().as_f32() < 1.);

    // A later return shows that undo puts the first one back in its place.
    pick(&mut lab, "add-return", 1)?;
    let reverb_only = arranged_audio(&lab).map_err(app_error)?;
    page(&mut lab, "routing")?;
    let delay = StripId::Return(buses(&lab)[1].id);
    press(&mut lab, &format!("mixer-{}", strip.key()))?;
    page(&mut lab, "routing")?;
    pick(&mut lab, "add-send", 0)?;
    let sends = strip.sends(&lab.snapshot()).map_err(app_error)?;
    assert_eq!(StripId::Return(sends[0].target), delay);
    let echoed = arranged_audio(&lab).map_err(app_error)?;
    assert!(
        difference(&reverb_only, &echoed) > 1e-3,
        "the delay is heard"
    );

    // One step removes the return and the send. Undo brings both back.
    let sending = lab.snapshot();
    press(&mut lab, &format!("mixer-{}", strip.key()))?;
    press(&mut lab, "remove-return")?;
    assert_eq!(buses(&lab).len(), 1);
    assert!(track.sends(&lab.snapshot()).map_err(app_error)?.is_empty());
    assert_eq!(selected.get()?, None);
    lab.history(pert_ui::KeyChord::primary('z'))?;
    assert_eq!(sending.document().data(), lab.snapshot().document().data());
    let _back = within_mix(&lab, &strip.key())?;
    drag(&mut lab, "master", "volume", false)?;
    let saved = lab.snapshot();
    let pcm = arranged_audio(&lab).map_err(app_error)?;
    crate::test_files::save_and_reopen(&mut lab.ui, &lab.root).map_err(app_error)?;
    lab.session = lab.commands.session()?;
    lab.root = lab.session.nav.root.borrow().clone().ok_or("new root")?;
    assert_ne!(saved.revision().instance(), lab.revision().instance());
    assert_eq!(saved.document(), lab.snapshot().document());
    assert!(samples(&pcm).eq(samples(&arranged_audio(&lab).map_err(app_error)?)));
    Ok(())
}

fn interrupted_drag(lab: &mut Lab, track: StripId, address: &str) -> TestResult {
    for replace in [false, true] {
        let control = within(&lab.ui, &lab.root, address, "send-level")?.ok_or("send")?;
        let start = lab.ui.bounds(&control)?.ok_or("send bounds")?.center();
        let end = start.offset(0., 25.)?;
        pointer(
            &mut lab.ui,
            start,
            PointerKind::Press(PointerButton::Primary),
        )?;
        pointer(&mut lab.ui, end, PointerKind::Move)?;
        let mut rows = track.sends(&lab.snapshot()).map_err(app_error)?;
        let owner = lab.session.owner.clone();
        if replace {
            owner
                .borrow_mut()
                .apply(track.set_sends(vec![]))
                .map_err(app_error)?;
        } else {
            rows[0].pre_fader = true;
        }
        owner
            .borrow_mut()
            .apply(track.set_sends(rows))
            .map_err(app_error)?;
        let changed = lab.revision();
        Driver::new(&mut lab.ui).settle()?;
        pointer(
            &mut lab.ui,
            end,
            PointerKind::Release(PointerButton::Primary),
        )?;
        Driver::new(&mut lab.ui).settle()?;
        assert_eq!(changed, lab.revision());
        lab.history(pert_ui::KeyChord::primary('z'))?;
        if replace {
            lab.history(pert_ui::KeyChord::primary('z'))?;
        }
    }
    Ok(())
}

/// The send level of a track changes the running mix at once. Other changes to a
/// send need a new plan, and the status says when it plays.
#[test]
fn sends_edited_during_playback_say_when_they_are_heard() -> TestResult {
    use crate::app::mixer::returns::draft;
    use perty_project::{document::TrackSendBinding, sampling::UnitValue};
    let mut setup = Lab::mount(arrangement::lab().map_err(app_error)?)?;
    place(&mut setup, 0.5)?;
    let candidate = setup.snapshot().document().candidate();
    let mut song = Song::of(candidate).map_err(app_error)?;
    let track = StripId::Track(song.core.snapshot().document().data().tracks[0].id());
    for _ in 0..2 {
        let add = draft(&song.core.snapshot(), None).map_err(app_error)?;
        song.apply(add).map_err(app_error)?;
    }
    let buses = song.core.snapshot().document().data().returns.clone();
    let (first, second) = (StripId::Return(buses[0].id), buses[1].id);
    for (from, target) in [(track, buses[0].id), (first, second)] {
        let send = TrackSendBinding {
            target,
            enabled: true,
            pre_fader: false,
            level: UnitValue::try_from(0.5)?,
        };
        song.apply(from.set_sends(vec![send])).map_err(app_error)?;
    }
    let mut lab = Lab::mount(song)?;
    lab.ui.set_viewport(Viewport::new(1920., 1000., 1.)?)?;
    show(&mut lab, Workspace::Arrangement)?;
    super::mini::toggle(&mut lab)?;
    lab.click("loop-song")?;
    lab.click("play")?;
    lab.wait("Playing arrangement")?;
    for (from, target) in [(track, buses[0].id), (first, second)] {
        let level = |lab: &Lab| -> Result<f32, Box<dyn std::error::Error>> {
            let sends = from.sends(&lab.snapshot()).map_err(app_error)?;
            Ok(sends[0].level.as_normalized().as_f32())
        };
        let before = level(&lab)?;
        let address = format!("mini-send-{}", target.as_u64());
        let knob = within(&lab.ui, &lab.root, &address, "send-level")?.ok_or("send")?;
        let _shown = lab.ui.reveal(&knob)?;
        Driver::new(&mut lab.ui).settle()?;
        drag(&mut lab, &address, "send-level", false)?;
        assert!(level(&lab)? < before);
        // Only the send of a track has a live target.
        if from == track {
            lab.wait("applied")?;
        } else {
            let ordinal = lab.revision().ordinal().as_u64();
            lab.wait(&format!("Arrangement · revision {ordinal}"))?;
        }
        assert!(lab.session.audition.playing_arrangement());
    }
    let mut sends = track.sends(&lab.snapshot()).map_err(app_error)?;
    sends[0].pre_fader = true;
    let owner = lab.session.owner.clone();
    owner
        .borrow_mut()
        .apply(track.set_sends(sends))
        .map_err(app_error)?;
    lab.wait("Updating arrangement")?;
    let ordinal = lab.revision().ordinal().as_u64();
    lab.wait(&format!("Arrangement · revision {ordinal}"))?;
    assert!(lab.session.audition.playing_arrangement());
    lab.click("stop")?;
    Ok(())
}

#[test]
fn follow_changes_the_subject_of_a_closed_inspector_without_opening_it() -> TestResult {
    let mut lab = Lab::mount(arrangement::lab().map_err(app_error)?)?;
    lab.ui.set_viewport(Viewport::new(1920., 1000., 1.)?)?;
    show(&mut lab, Workspace::Mixer)?;
    let open = |lab: &Lab| -> Result<bool, Box<dyn std::error::Error>> {
        Ok(within_mix(lab, "master-inspector").is_ok())
    };
    press(&mut lab, "select-master")?;
    assert!(!open(&lab)?, "following does not open the inspector");
    inspector(&mut lab)?;
    assert!(open(&lab)?, "it had followed the selection while closed");
    Ok(())
}
