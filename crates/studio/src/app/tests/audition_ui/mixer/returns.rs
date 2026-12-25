//! Adding a return, sending to it and removing it again, by hand.
use super::*;
use perty_project::document::ReturnBus;

fn within_mix(lab: &Lab, key: &str) -> Result<WidgetId, Box<dyn std::error::Error>> {
    // The inspector has a page called "mix" as well, so start from the editor's tab.
    let views = (lab.ui.find_descendant(&lab.root, "views")?).ok_or("views")?;
    let mix = lab.ui.find(&views, &["mixer"])?.ok_or("mixer")?;
    (lab.ui.find_descendant(&mix, key)?).ok_or_else(|| format!("missing {key}").into())
}

fn press(lab: &mut Lab, key: &str) -> TestResult {
    let id = within_mix(lab, key)?;
    let mut driver = Driver::new(&mut lab.ui);
    driver.click(&id)?;
    driver.settle()?;
    Ok(())
}

fn pick(lab: &mut Lab, menu: &str, index: usize) -> TestResult {
    let menu = within_mix(lab, menu)?;
    let mut driver = Driver::new(&mut lab.ui);
    let trigger = driver.exposed_part(&menu, "trigger")?;
    let items = driver.exposed_part(&menu, "items")?;
    driver.click(&trigger)?;
    driver.click_item(&items, index)?;
    driver.settle()?;
    Ok(())
}

fn page(lab: &mut Lab, key: &str) -> TestResult {
    let tabs = within_mix(lab, "music-tabs")?;
    lab.ui.reveal_child(&tabs, key)?;
    Driver::new(&mut lab.ui).settle()?;
    Ok(())
}

fn buses(lab: &Lab) -> Vec<ReturnBus> {
    lab.snapshot().document().data().returns.clone()
}

fn difference(a: &[u8], b: &[u8]) -> f32 {
    (samples(a).zip(samples(b))).fold(0., |most, (a, b)| most.max((a - b).abs()))
}

#[test]
fn a_track_sends_to_a_new_return_until_the_return_is_removed() -> TestResult {
    let mut lab = Lab::mount(arrangement::lab().map_err(app_error)?)?;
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
    Ok(())
}
