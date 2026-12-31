//! New settings in a playing arrangement.
use super::{fields::service, *};
use perty_core::units::{DeviceSampleRate, Gain};
use perty_project::{
    authoring::operations::{AtomicEdit, ProjectOperation, RoutingEdit},
    values::LinearGain,
};
use perty_render::owned_patch::jobs::{ArrangementPlayback, SettingsAttempt};
use std::collections::BTreeMap;

pub(super) fn render(song: &mut ArrangementPlayback, blocks: usize) -> Result<Vec<f32>, JobError> {
    let mut pcm = vec![0.0; blocks * 512];
    for block in pcm.chunks_mut(512) {
        let _progress = song.render(block, false)?;
    }
    Ok(pcm)
}

#[test]
fn a_new_setting_leaves_every_note_and_tail_of_the_song_alone() -> Test {
    let path = bundled("assets/examples/native-projects")?
        .into_iter()
        .find(|path| path.to_string_lossy().contains("Sidechain Demo"))
        .ok_or("song")?;
    let mut service = service(&path)?;
    let before = service.snapshot();
    let master = before.document().data().master.clone();
    let half = master.volume.as_gain().as_f32() / 2.0;
    let edit = ProjectOperation::Routing(RoutingEdit::SetMasterVolume {
        master: master.id,
        volume: LinearGain::try_from(Gain::new(half)?)?,
    });
    let _done = service.execute(before.revision().expected(), AtomicEdit::single(edit))?;
    let after = service.snapshot();

    let rate = DeviceSampleRate::DVD_QUALITY;
    let mut untouched = ArrangementPlayback::prepare(&before, rate)?;
    let mut changed = ArrangementPlayback::prepare(&before, rate)?;
    assert_eq!(render(&mut untouched, 100)?, render(&mut changed, 100)?);

    let base = changed.settings_base().clone();
    let (first, second) = (base.prepare(&after)?, base.prepare(&after)?);
    let held = BTreeMap::new();
    assert!(matches!(
        changed.change_settings(first, &held)?,
        SettingsAttempt::Taken
    ));
    assert!(matches!(
        changed.change_settings(second, &held)?,
        SettingsAttempt::Stale
    ));
    // The volume glides to its new value.
    let _ = (render(&mut untouched, 20)?, render(&mut changed, 20)?);
    let (whole, halved) = (render(&mut untouched, 200)?, render(&mut changed, 200)?);
    assert!(whole.iter().any(|sample| sample.abs() > 0.01));
    for (whole, halved) in whole.iter().zip(&halved) {
        assert!((whole / 2.0 - halved).abs() < 1e-5, "{whole} {halved}");
    }
    untouched.stop()?;
    changed.stop()?;
    Ok(())
}
