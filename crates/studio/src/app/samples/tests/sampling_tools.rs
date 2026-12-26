use super::*;
use crate::song::Song;
use perty_project::authoring::operations::HistoryDirection;

#[test]
fn crossfade_blends_both_channels_and_skips_the_head() -> Result<(), Error> {
    let mut song = Song::phrase_lab()?;
    let root = MidiNote::new(60)?;
    song.apply(library::create(
        stereo()?,
        "Stereo".into(),
        SampleOrigin::Generated {},
        root,
    )?)?;
    let snap = song.core.snapshot();
    let sample = &snap.document().data().sampling.samples()[0];
    let shape = asset(&snap, sample)?.pcm_shape().ok_or("PCM")?;
    let bounds = region(0, 4)?;
    let repeat = SampleLoop::new(bounds, SampleFrameLength::new(2));
    let defaults = SampleDefaults::new(Some(root), None, Some(repeat))?;
    let preview = Preview::new(sample.id(), library::settings(defaults, shape)?, root);
    let output: Vec<_> = preview
        .frames(&snap, DeviceSampleRate::DVD_QUALITY)?
        .take(8)
        .collect();
    assert_eq!(output.len(), 8);
    assert_eq!(output[2], [0.5, 0.25]);
    for (a, b) in output[3].into_iter().zip([0.0625, -0.125]) {
        assert!((a - b).abs() < 0.000001);
    }
    assert_eq!(output[2..6], output[4..8]);
    assert!(loops::checked(bounds, SampleLoop::new(bounds, SampleFrameLength::new(3))).is_err());
    assert!(loops::checked(region(1, 5)?, repeat).is_err());
    Ok(())
}

#[test]
fn search_uses_the_selected_range_and_rejects_dc() -> Result<(), Error> {
    use loops::Search;
    let shape = perty_project::assets::PcmShape::new(
        DeviceSampleRate::DVD_QUALITY.try_into()?,
        2.try_into()?,
        256.try_into()?,
    );
    let data: Vec<_> = (0..256)
        .flat_map(|i| [0., if i % 16 < 8 { 0.25 } else { -0.25 }])
        .collect();
    let pcm = CanonicalAsset::from_pcm(shape, &data)?;
    let selection = region(19, 235)?;
    assert_eq!(Search::Snap.find(&pcm, selection)?, region(24, 232)?);
    assert_eq!(Search::Snap.find(&pcm, region(24, 232)?)?, region(24, 232)?);
    let found = Search::Loop.find(&pcm, selection)?;
    assert!(selection.contains(found));
    assert_eq!(found.length().as_u64() % 16, 0);
    let dc = CanonicalAsset::from_pcm(shape, &[0.25; 512])?;
    for mode in [Search::Snap, Search::Loop] {
        assert!(mode.find(&dc, selection).is_err());
        assert!(mode.find(&pcm, region(7, 8)?).is_err());
    }
    Ok(())
}

#[test]
fn map_layouts_are_atomic_and_keep_zone_identity() -> Result<(), Error> {
    use distribute::Layout;
    let mut song = Song::phrase_lab()?;
    song.apply(library::tone()?)?;
    let start = song.core.snapshot();
    let map = &start.document().data().sampling.maps()[0];
    let zone = map.zones()[0];
    let id = map.id();
    let s = zone.settings();
    let other = SampleZoneSettings::new(
        s.keys(),
        s.velocities(),
        MidiNote::new(57)?,
        s.fine_tune(),
        s.region(),
        s.loop_region(),
        s.gain(),
    )?;
    song.apply(ProjectOperation::EditSampleMap {
        map: id,
        action: SampleMapAction::Append {
            sample: zone.sample(),
            settings: other,
        },
    })?;
    let before = song.core.snapshot();
    assert!(Layout::Pads(MidiNote::new(127)?).edit(&before, id).is_err());
    song.apply_all(Layout::Roots.edit(&before, id)?)?;
    let spread = song.core.snapshot();
    let zones = spread.document().data().sampling.maps()[0].zones();
    assert_eq!(zones[0].id(), zone.id());
    assert_eq!(
        zones[0].settings().keys(),
        KeyRange::new(MidiNote::new(64)?, MidiNote::new(127)?)?
    );
    assert_eq!(
        zones[1].settings().keys(),
        KeyRange::new(MidiNote::new(0)?, MidiNote::new(63)?)?
    );
    song.apply_all(Layout::Pads(MidiNote::new(36)?).edit(&spread, id)?)?;
    let pads = song.core.snapshot();
    for ((z, original), pitch) in pads.document().data().sampling.maps()[0]
        .zones()
        .iter()
        .zip(zones)
        .zip([36, 37])
    {
        let key = MidiNote::new(pitch)?;
        assert_eq!(z.id(), original.id());
        assert_eq!(z.settings().keys(), KeyRange::new(key, key)?);
        assert_eq!(z.settings().root_key(), key);
        assert_eq!(z.settings().velocities(), original.settings().velocities());
    }
    song.core
        .change_history(pads.revision().expected(), HistoryDirection::Undo)?;
    assert_eq!(song.core.snapshot().document(), spread.document());
    Ok(())
}

#[test]
fn source_positions_follow_rate_pitch_and_short_crossfades() -> Result<(), Error> {
    let mut song = Song::phrase_lab()?;
    let shape = perty_project::assets::PcmShape::new(
        DeviceSampleRate::new(32000)?.try_into()?,
        1.try_into()?,
        4.try_into()?,
    );
    let pcm = CanonicalAsset::from_pcm(shape, &[0., 0.5, 0.3, 0.1])?;
    let root = MidiNote::C4;
    song.apply(library::create(
        pcm,
        "Tiny".into(),
        SampleOrigin::Generated {},
        root,
    )?)?;
    let snap = song.core.snapshot();
    let sample = snap.document().data().sampling.samples()[0].id();
    let span = region(2, 4)?;
    let repeat = SampleLoop::new(span, SampleFrameLength::new(1));
    let defaults = SampleDefaults::new(Some(root), Some(span), Some(repeat))?;
    let preview = Preview::new(sample, library::settings(defaults, shape)?, root);
    let positions: Vec<_> = preview
        .positioned(&snap, DeviceSampleRate::DVD_QUALITY)?
        .take(100)
        .map(|(f, _)| f.as_u64())
        .collect();
    assert_eq!(positions.len(), 100);
    assert_eq!(&positions[..3], &[2, 2, 3]);
    assert!(positions[3..].iter().all(|f| *f == 3));
    let up = Preview::new(
        sample,
        library::settings(defaults, shape)?,
        MidiNote::new(root.as_u8() + 12)?,
    );
    assert_eq!(
        up.positioned(&snap, DeviceSampleRate::DVD_QUALITY)?
            .nth(1)
            .ok_or("second")?
            .0
            .as_u64(),
        3
    );
    Ok(())
}
