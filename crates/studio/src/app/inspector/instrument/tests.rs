use super::*;

#[test]
fn refused_key_range_restores_the_slider_without_another_edit() -> Result<(), Error> {
    use pert_ui::{Viewport, testing::Driver};
    let mut ui = crate::test_runtime();
    ui.set_viewport(Viewport::new(360., 80., 1.)?)?;
    let held = KeyRange::new(key(48)?, key(72)?)?;
    let range = super::super::key_range::interval(held)?;
    let pair = ui.signal(range);
    let attempts = Rc::new(std::cell::Cell::new(0));
    let count = attempts.clone();
    let slider =
        super::super::key_range::slider(&ui, pair.clone(), Formats::new().key, move |proposed| {
            assert_ne!(proposed, held);
            count.set(count.get() + 1);
            Ok(Some(held))
        })?;
    let id = ui.mount_tree(slider)?;
    Driver::new(&mut ui).settle().map_err(|e| e.to_string())?;
    ui.focus(&id)?;
    Driver::new(&mut ui)
        .key(KeyCode::ArrowRight)
        .map_err(|e| e.to_string())?;
    assert_eq!(pair.get()?, range);
    assert_eq!(attempts.get(), 1);
    Ok(())
}

#[test]
fn shown_numbers_are_short_and_tags_are_clean() {
    assert_eq!(decimals(-0.001), "0");
    assert_eq!(decimals(100.0), "100");
    assert_eq!(decimals(12.5), "12.5");
    assert_eq!(tags(" bass, , warm "), ["bass", "warm"]);
}

/// Counts its turns and may refuse one.
struct Probe {
    turns: std::cell::Cell<usize>,
    refusal: Option<&'static str>,
}

impl Follow for Probe {
    fn follow(&self, _: &InstrumentInstance) -> Result<(), RuntimeError> {
        self.turns.set(self.turns.get() + 1);
        match self.refusal {
            Some(reason) => Err(pert_ui::ApplicationError::from(reason.to_owned()).into()),
            None => Ok(()),
        }
    }
}

#[test]
fn a_refusing_control_leaves_no_other_control_behind() -> Result<(), Error> {
    let ui = crate::test_runtime();
    let song = crate::song::Song::connection_lab()?;
    let snapshot = song.core.snapshot();
    let instance = &snapshot.document().data().instruments[0];
    let shown = super::super::key_range::interval(instance.performance.key_range)?;
    let other = super::super::key_range::interval(KeyRange::new(key(1)?, key(2)?)?)?;
    assert_ne!(shown, other);
    for refusals in [
        [None, None, None],
        [Some("first"), None, None],
        [None, Some("second"), Some("third")],
        [Some("first"), None, Some("third")],
    ] {
        let probes = refusals.map(|refusal| Probe {
            turns: Default::default(),
            refusal,
        });
        let pair = ui.signal(other);
        let result = follow_all(probes.iter().map(|probe| probe as _), &pair, instance);
        let expected = refusals.into_iter().flatten().next();
        match (result, expected) {
            (Ok(()), None) => {}
            (Err(error), Some(reason)) => assert!(error.to_string().contains(reason), "{error}"),
            (result, expected) => panic!("{result:?} instead of {expected:?}"),
        }
        assert!(probes.iter().all(|probe| probe.turns.get() == 1));
        assert_eq!(pair.get()?, shown);
    }
    Ok(())
}

#[test]
fn following_reaches_every_group_and_the_key_range() -> Result<(), Error> {
    let mut ui = crate::test_runtime();
    let song = crate::song::Song::connection_lab()?;
    let snapshot = song.core.snapshot();
    let mut instance = snapshot.document().data().instruments[0].clone();
    let owner: SongOwner = Rc::new(std::cell::RefCell::new(song));
    let status = ui.signal(String::new());
    let settings = Settings::new(&mut ui, &owner, &status, &instance)?;
    assert_eq!(settings.controls().count(), 34);
    instance.name = "Followed".to_owned();
    instance.patch.metadata.version = "9.9".to_owned();
    instance.performance.max_voices = VoiceLimit::try_from(3)?;
    let held = KeyRange::new(key(40)?, key(50)?)?;
    instance.performance.key_range = held;
    instance.channel.mix.mute = !instance.channel.mix.mute;
    settings.follow(&instance)?;
    assert_eq!(settings.identity.name.value.get()?, "Followed");
    assert_eq!(settings.credits.patch_version.value.get()?, "9.9");
    let base = |number: &Number<i64>| -> Result<i64, Error> {
        Ok(number.parameter.snapshot().get()?.base)
    };
    assert_eq!(base(&settings.voices.voices)?, 3);
    assert_eq!(base(&settings.playing.low)?, 40);
    assert_eq!(base(&settings.playing.high)?, 50);
    assert_eq!(settings.output.mute.value.get()?, instance.channel.mix.mute);
    assert_eq!(
        settings.pair.get()?,
        super::super::key_range::interval(held)?
    );
    Ok(())
}
