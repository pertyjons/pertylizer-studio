//! What the strips say about the sound behind them.
use super::*;
use perty_project::authoring::operations::{ProjectOperation, TrackEdit};
use perty_render::owned_patch::jobs::ObservationTarget;

fn text(lab: &mut Lab, strip: &str, key: &str) -> Result<String, Box<dyn std::error::Error>> {
    let id = within(&lab.ui, &lab.root, strip, key)?.ok_or_else(|| format!("{strip} {key}"))?;
    let name = Driver::new(&mut lab.ui).semantics(&id)?.name;
    Ok(name.ok_or("no text")?)
}

fn playing(song: crate::song::Song) -> Result<Lab, Box<dyn std::error::Error>> {
    let mut lab = Lab::mount(song)?;
    lab.ui.set_viewport(Viewport::new(1920., 1000., 1.)?)?;
    show(&mut lab, Workspace::Mixer)?;
    lab.click("loop-song")?;
    lab.click("play")?;
    lab.wait("Playing arrangement")?;
    let deadline = Instant::now() + Duration::from_secs(5);
    let levels = lab.session.audition.meters();
    while !levels
        .get()?
        .is_some_and(|w| w.levels().unavailable.is_none())
    {
        assert!(Instant::now() < deadline, "no readings");
        std::thread::sleep(Duration::from_millis(5));
        Driver::new(&mut lab.ui).settle()?;
    }
    Ok(lab)
}

fn arranged() -> Result<crate::song::Song, Box<dyn std::error::Error>> {
    let mut setup = Lab::mount(arrangement::lab().map_err(app_error)?)?;
    place(&mut setup, 0.5)?;
    let candidate = setup.snapshot().document().candidate();
    Ok(crate::song::Song::of(candidate).map_err(app_error)?)
}

#[test]
fn silent_unrendered_and_unbound_tracks_are_told_apart() -> TestResult {
    let mut setup = Lab::mount(arrangement::lab().map_err(app_error)?)?;
    place(&mut setup, 0.5)?;
    let data = setup.snapshot().document().data().clone();
    let [Track::Instrument(first), Track::Instrument(second)] = &data.tracks[..] else {
        return Err("tracks".into());
    };
    setup.click("add-track")?;
    let mut candidate = setup.snapshot().document().candidate();
    assert_eq!(candidate.tracks.len(), 3);
    let Some(Track::Instrument(third)) = candidate.tracks.last_mut() else {
        return Err("third".into());
    };
    third.instrument = None;
    let third = third.id;
    let mut song = crate::song::Song::of(candidate).map_err(app_error)?;
    let muted = StripId::Track(first.id);
    let mut mix = first.mix.clone();
    mix.mute = true;
    song.apply(muted.set_mix(mix)).map_err(app_error)?;

    let mut lab = playing(song)?;
    let key = |id| StripId::Track(id).key();
    assert_eq!(text(&mut lab, &key(first.id), "membership")?, "Peak · dBFS");
    assert_eq!(text(&mut lab, &key(first.id), "peak-L")?, "L  −∞");
    assert_eq!(
        text(&mut lab, &key(second.id), "membership")?,
        "No rendered channel"
    );
    assert_eq!(text(&mut lab, &key(second.id), "peak-L")?, "L  —");
    assert_eq!(text(&mut lab, &key(third), "membership")?, "Unbound");
    assert_eq!(text(&mut lab, &key(third), "peak-L")?, "L  —");
    lab.click("stop")?;
    assert_eq!(text(&mut lab, &key(first.id), "peak-L")?, "L  —");
    Ok(())
}

#[test]
fn a_clipless_track_shares_the_reading_of_its_instrument() -> TestResult {
    let mut song = arranged()?;
    let data = song.core.snapshot().document().data().clone();
    let [Track::Instrument(first), Track::Instrument(second)] = &data.tracks[..] else {
        return Err("tracks".into());
    };
    let other = StripId::Track(second.id);
    song.apply(other.set_mix(first.mix.clone()))
        .map_err(app_error)?;
    song.apply(ProjectOperation::Track(TrackEdit::BindInstrument {
        track: second.id,
        instrument: first.instrument,
    }))
    .map_err(app_error)?;
    let mut lab = playing(song)?;
    let members = format!("Shared · {}, {}", first.id.as_u64(), second.id.as_u64());
    for id in [first.id, second.id] {
        let strip = StripId::Track(id).key();
        assert_eq!(text(&mut lab, &strip, "membership")?, members);
    }
    lab.click("stop")?;
    Ok(())
}

/// Both mixers and the inspector read the same windows.
#[test]
fn every_master_shows_the_same_window() -> TestResult {
    let mut lab = playing(arranged()?)?;
    let levels = lab.session.audition.meters();
    for (view, strip) in [
        (Workspace::Mixer, "master"),
        (Workspace::Mixer, "master-inspector"),
        (Workspace::Arrangement, "mini-master"),
    ] {
        show(&mut lab, view)?;
        if strip == "master-inspector" {
            super::returns::press(&mut lab, "select-master")?;
            super::returns::inspector(&mut lab)?;
        }
        if view == Workspace::Arrangement {
            super::mini::toggle(&mut lab)?;
        }
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            Driver::new(&mut lab.ui).settle()?;
            let window = levels.get()?.ok_or("window")?;
            let peak = window.levels().master.sides()[0].ok_or("peak")?.as_f32();
            if peak > 0. {
                let expected = format!("L  {:.1}", 20. * peak.log10());
                assert_eq!(text(&mut lab, strip, "peak-L")?, expected);
                break;
            }
            assert!(Instant::now() < deadline, "no peak");
            std::thread::sleep(Duration::from_millis(5));
        }
        let sources = &levels.get()?.ok_or("window")?;
        let channel = |t: &ObservationTarget| matches!(t, ObservationTarget::TrackChannel { .. });
        assert!(sources.levels().sources.keys().any(channel));
    }
    lab.click("stop")?;
    Ok(())
}

#[test]
fn a_gap_hides_the_master_but_missing_channels_do_not() -> TestResult {
    let mut lab = playing(arranged()?)?;
    let track = StripId::Track(lab.snapshot().document().data().tracks[0].id()).key();
    let window = lab.session.audition.meters().get()?.ok_or("window")?;
    lab.click("stop")?;
    let mut levels = window.levels().clone();
    levels.unavailable = Some("Mixer tap capacity".into());
    lab.session.audition.simulate_meters(levels.clone())?;
    Driver::new(&mut lab.ui).settle()?;
    assert_eq!(text(&mut lab, &track, "membership")?, "Mixer tap capacity");
    assert_eq!(text(&mut lab, "master", "membership")?, "Peak · dBFS");
    assert_ne!(text(&mut lab, "master", "peak-L")?, "L  N/A");
    levels.master_gap = true;
    lab.session.audition.simulate_meters(levels)?;
    Driver::new(&mut lab.ui).settle()?;
    assert_eq!(text(&mut lab, "master", "membership")?, "Meter gap");
    assert_eq!(text(&mut lab, "master", "peak-L")?, "L  N/A");
    Ok(())
}
