use super::*;

#[test]
fn edits_keep_stereo_frames_and_use_exclusive_bounds() -> Result<(), Error> {
    use process::Edit::*;
    let pcm = stereo()?;
    let range = region(1, 4)?;
    let edit = |action: process::Edit, r| -> Result<Vec<f32>, Error> {
        let result = action.render(&pcm, r)?;
        Ok(audio::words(&result)
            .ok_or("PCM")?
            .iter()
            .copied()
            .map(f32::from_le_bytes)
            .collect())
    };
    assert_eq!(edit(Crop, range)?, edit(Trim, region(0, 5)?)?);
    assert_eq!(edit(Reverse, range)?, [0.125, 0., 0.5, 0.25, 0., -0.25]);
    assert_eq!(edit(FadeIn, range)?, [0., 0., 0.25, 0.125, 0.125, 0.]);
    assert_eq!(edit(FadeOut, range)?, [0., -0.25, 0.25, 0.125, 0., 0.]);
    assert_eq!(edit(Invert, range)?, [0., 0.25, -0.5, -0.25, -0.125, 0.]);
    assert_eq!(edit(Mono, range)?, [-0.125, 0.375, 0.0625]);
    let normalized = edit(Normalize, range)?;
    assert!((normalized[2] - 0.891_250_9).abs() < 0.000001);
    assert_eq!(normalized[1], -normalized[2] / 2.);
    assert_eq!(
        process::auto_gain(&pcm, range)?.as_gain().as_f32(),
        normalized[2] * 2.
    );
    for action in [Trim, Normalize, FadeIn, FadeOut] {
        assert!(edit(action, region(0, 1)?).is_err());
    }
    assert!(edit(Crop, region(4, 6)?).is_err());
    Ok(())
}

#[test]
fn processed_copy_has_its_own_map_and_round_trips() -> Result<(), Error> {
    use crate::song::Song;
    use perty_project::authoring::operations::HistoryDirection;
    let mut song = Song::phrase_lab()?;
    song.apply(library::tone()?)?;
    let before = song.core.snapshot();
    let data = &before.document().data().sampling;
    let id = data.samples()[0].id();
    song.apply(process::Edit::Crop.operation(&before, id, region(5, 105)?)?)?;
    let after = song.core.snapshot();
    let edited = &after.document().data().sampling;
    assert_eq!(edited.samples().len(), 2);
    assert_eq!(edited.maps().len(), 2);
    assert_eq!(edited.samples()[0], data.samples()[0]);
    assert_eq!(edited.maps()[0], data.maps()[0]);
    let zone = edited.maps()[1].zones()[0];
    assert_eq!(zone.sample(), edited.samples()[1].id());
    assert_eq!(zone.settings().root_key().as_u8(), 69);
    assert_eq!(zone.settings().region(), region(0, 100)?);
    song.core
        .change_history(after.revision().expected(), HistoryDirection::Undo)?;
    // Undo retains the allocation high-water mark to prevent ID reuse.
    assert_eq!(&song.core.snapshot().document().data().sampling, data);
    song.core.change_history(
        song.core.snapshot().revision().expected(),
        HistoryDirection::Redo,
    )?;
    assert_eq!(song.core.snapshot().document(), after.document());
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("crop.ptz.zip");
    assert!(matches!(
        song.save_native(&path)?,
        crate::song::SaveOutcome::Durable
    ));
    let reopened = Song::open_native(&path)?.core.snapshot();
    assert_eq!(reopened.document(), after.document());
    assert_eq!(
        asset(&reopened, &edited.samples()[1])?.bytes(),
        asset(&after, &edited.samples()[1])?.bytes()
    );
    Ok(())
}

#[test]
fn dc_edges_and_channel_extraction_use_only_the_selection() -> Result<(), Error> {
    use process::Edit::*;
    let pcm = stereo()?;
    let range = region(1, 4)?;
    let samples = |op: process::Edit| -> Result<Vec<f32>, Error> {
        let output = op.render(&pcm, range)?;
        Ok(audio::words(&output)
            .ok_or("PCM")?
            .iter()
            .map(|w| f32::from_le_bytes(*w))
            .collect())
    };
    assert_eq!(samples(Left)?, [0., 0.5, 0.125]);
    assert_eq!(samples(Right)?, [-0.25, 0.25, 0.]);
    assert!(
        Right
            .render(&Left.render(&pcm, range)?, region(0, 3)?)
            .is_err()
    );
    assert_eq!(samples(DeClick)?, [0., 0., 0.5, 0.25, 0., 0.]);
    assert!(DeClick.render(&pcm, region(1, 3)?).is_err());
    let corrected = samples(RemoveDc)?;
    for ch in 0..2 {
        assert!(corrected.iter().skip(ch).step_by(2).sum::<f32>().abs() < 1e-6);
    }
    assert_eq!(corrected[1], -0.25);
    Ok(())
}

#[test]
fn attacks_become_adjacent_one_shots_in_one_undo_step() -> Result<(), Error> {
    use crate::song::Song;
    use perty_project::authoring::operations::HistoryDirection;
    let mut song = Song::phrase_lab()?;
    let shape = perty_project::assets::PcmShape::new(
        DeviceSampleRate::DVD_QUALITY.try_into()?,
        2.try_into()?,
        12000.try_into()?,
    );
    let mut data = vec![0.; 24000];
    for start in [500, 4500, 8500] {
        data[start * 2..start * 2 + 2].copy_from_slice(&[0.75, -0.75]);
    }
    let pcm = CanonicalAsset::from_pcm(shape, &data)?;
    assert!(process::transient::slices(&pcm, region(0, 4000)?).is_err());
    assert_eq!(
        process::transient::slices(&pcm, region(4000, 9000)?)?,
        [region(4000, 8500)?, region(8500, 9000)?]
    );
    song.apply(library::create(
        pcm,
        "Hits".into(),
        SampleOrigin::Generated {},
        MidiNote::new(60)?,
    )?)?;
    let before = song.core.snapshot();
    let map = &before.document().data().sampling.maps()[0];
    let slice = |key| distribute::slice(&before, map.id(), map.zones()[0].id(), key);
    assert!(slice(MidiNote::new(126)?).is_err());
    song.apply_all(slice(MidiNote::new(36)?)?)?;
    let after = song.core.snapshot();
    let zones = after.document().data().sampling.maps()[0].zones();
    assert_eq!(zones.len(), 3);
    for (i, expected) in [region(0, 4500)?, region(4500, 8500)?, region(8500, 12000)?]
        .into_iter()
        .enumerate()
    {
        let z = zones[i];
        let key = MidiNote::new(36 + u8::try_from(i)?)?;
        assert_eq!(z.sample(), map.zones()[0].sample());
        assert_eq!(z.settings().region(), expected);
        assert_eq!(z.settings().keys(), KeyRange::new(key, key)?);
        assert_eq!(z.settings().root_key(), key);
        assert!(z.settings().loop_region().is_none());
    }
    song.core
        .change_history(after.revision().expected(), HistoryDirection::Undo)?;
    assert_eq!(
        before.document().data().sampling,
        song.core.snapshot().document().data().sampling
    );
    Ok(())
}

#[test]
fn low_frequency_attacks_survive_the_detection_floor() -> Result<(), Error> {
    let shape = perty_project::assets::PcmShape::new(
        DeviceSampleRate::DVD_QUALITY.try_into()?,
        1.try_into()?,
        19200.try_into()?,
    );
    let mut data = vec![0.; 19200];
    for start in [0, 14400] {
        for i in 0..4800_u16 {
            data[start + usize::from(i)] = (f32::from(i) * std::f32::consts::TAU / 480.).sin();
        }
    }
    let pcm = CanonicalAsset::from_pcm(shape, &data)?;
    let hits = process::transient::slices(&pcm, region(0, 19200)?)?;
    assert_eq!(hits.len(), 2);
    assert!((14400..14410).contains(&hits[1].start().as_u64()));
    Ok(())
}

#[test]
fn beat_grid_slices_match_tempo_divisions_and_commit_atomically() -> Result<(), Error> {
    use crate::song::Song;
    use perty_project::authoring::operations::HistoryDirection;
    use process::beat_grid::{BeatDivision, slices};

    // 48 kHz, 2.0 seconds = 96,000 frames = 4 quarter-note beats at 120 BPM.
    let shape = perty_project::assets::PcmShape::new(
        DeviceSampleRate::DVD_QUALITY.try_into()?,
        1.try_into()?,
        96_000.try_into()?,
    );
    let pcm = CanonicalAsset::from_pcm(shape, &vec![0.1; 96_000])?;

    let quarters = slices(&pcm, region(0, 96_000)?, 120.0, BeatDivision::Quarter)?;
    assert_eq!(
        quarters,
        [
            region(0, 24_000)?,
            region(24_000, 48_000)?,
            region(48_000, 72_000)?,
            region(72_000, 96_000)?,
        ]
    );
    let eighths = slices(&pcm, region(0, 96_000)?, 120.0, BeatDivision::Eighth)?;
    assert_eq!(eighths.len(), 8);
    let sixteenths = slices(&pcm, region(0, 96_000)?, 120.0, BeatDivision::Sixteenth)?;
    assert_eq!(sixteenths.len(), 16);
    let triplets = slices(&pcm, region(0, 96_000)?, 120.0, BeatDivision::EighthTriplet)?;
    assert_eq!(triplets.len(), 12);
    assert_eq!(triplets[0], region(0, 8_000)?);

    // 90 BPM: 1 beat = 48000 * 60 / 90 = 32,000 frames -> 3 equal beats in 96,000 frames.
    let at_90 = slices(&pcm, region(0, 96_000)?, 90.0, BeatDivision::Quarter)?;
    assert_eq!(
        at_90,
        [
            region(0, 32_000)?,
            region(32_000, 64_000)?,
            region(64_000, 96_000)?,
        ]
    );

    // 130 BPM, 4 beats = 88,615.38 frames: a file rounded up to 88,616 frames must absorb the
    // 1-frame remainder into the 4th slice instead of creating a 1-frame 5th slice (Claude M4).
    let shape_130 = perty_project::assets::PcmShape::new(
        DeviceSampleRate::DVD_QUALITY.try_into()?,
        1.try_into()?,
        88_616.try_into()?,
    );
    let pcm_130 = CanonicalAsset::from_pcm(shape_130, &vec![0.1; 88_616])?;
    let at_130 = slices(&pcm_130, region(0, 88_616)?, 130.0, BeatDivision::Quarter)?;
    assert_eq!(at_130.len(), 4);
    assert_eq!(at_130.last().unwrap().end(), SampleFrame::new(88_616));

    // Too short for a full bar (4 beats = 96,000 frames -> 0 interior splits).
    assert!(slices(&pcm, region(0, 96_000)?, 120.0, BeatDivision::Bar).is_err());
    // Invalid BPM refused.
    assert!(slices(&pcm, region(0, 96_000)?, 0.0, BeatDivision::Quarter).is_err());
    assert!(slices(&pcm, region(0, 96_000)?, f64::NAN, BeatDivision::Quarter).is_err());

    // Commit via distribute::slice_beat_grid at project tempo (default 120 BPM) with atomic undo.
    let mut song = Song::phrase_lab()?;
    song.apply(library::create(
        pcm,
        "Loop".into(),
        SampleOrigin::Generated {},
        MidiNote::new(60)?,
    )?)?;
    let before = song.core.snapshot();
    let map = &before.document().data().sampling.maps()[0];
    let edit = distribute::slice_beat_grid(
        &before,
        map.id(),
        map.zones()[0].id(),
        MidiNote::new(36)?,
        BeatDivision::Quarter,
    )?;
    song.apply_all(edit)?;
    let after = song.core.snapshot();
    let zones = after.document().data().sampling.maps()[0].zones();
    assert_eq!(zones.len(), 4);
    for (i, expected) in quarters.into_iter().enumerate() {
        assert_eq!(zones[i].settings().region(), expected);
        let key = MidiNote::new(36 + u8::try_from(i)?)?;
        assert_eq!(zones[i].settings().keys(), KeyRange::new(key, key)?);
    }
    song.core
        .change_history(after.revision().expected(), HistoryDirection::Undo)?;
    assert_eq!(
        before.document().data().sampling,
        song.core.snapshot().document().data().sampling
    );
    Ok(())
}

#[test]
fn manual_slice_markers_adjust_clamp_split_remove_and_commit_to_zones() -> Result<(), Error> {
    use crate::song::Song;
    use process::beat_grid::{BeatDivision, SliceMarkers, slices};

    let shape = perty_project::assets::PcmShape::new(
        DeviceSampleRate::DVD_QUALITY.try_into()?,
        1.try_into()?,
        96_000.try_into()?,
    );
    let pcm = CanonicalAsset::from_pcm(shape, &vec![0.2; 96_000])?;
    let full = region(0, 96_000)?;
    let initial = slices(&pcm, full, 120.0, BeatDivision::Quarter)?;
    let mut markers = SliceMarkers::from_regions(full, &initial)?;
    assert_eq!(markers.slice_count(), 4);
    assert_eq!(
        markers.boundaries(),
        &[
            SampleFrame::new(24_000),
            SampleFrame::new(48_000),
            SampleFrame::new(72_000),
        ]
    );

    // Dragging marker #0 past marker #1 clamps strictly inside (0+1 ..= 48_000-1).
    let clamped = markers.move_boundary(0, SampleFrame::new(60_000))?;
    assert_eq!(clamped, SampleFrame::new(47_999));

    // Nudge back and move cleanly to 20_000.
    assert_eq!(
        markers.move_boundary(0, SampleFrame::new(20_000))?,
        SampleFrame::new(20_000)
    );
    assert_eq!(markers.nudge_boundary(0, 500)?, SampleFrame::new(20_500));
    assert_eq!(markers.nudge_boundary(0, -100)?, SampleFrame::new(20_400));

    // Remove middle marker -> 3 slices: [0..20400], [20400..72000], [72000..96000].
    markers.remove_boundary(1)?;
    assert_eq!(markers.slice_count(), 3);

    // Split longest slice ([20400..72000], midpoint 46200) -> 4 slices again.
    let inserted = markers.split_longest()?;
    assert_eq!(inserted, 1);
    assert_eq!(markers.boundaries()[1], SampleFrame::new(46_200));

    // Duplicate or out-of-bounds marker is refused.
    assert!(markers.add_boundary(SampleFrame::new(46_200)).is_err());
    assert!(markers.add_boundary(SampleFrame::new(0)).is_err());
    assert!(markers.add_boundary(SampleFrame::new(96_000)).is_err());

    // Commit adjusted markers to ordinary SampleZones.
    let mut song = Song::phrase_lab()?;
    song.apply(library::create(
        pcm,
        "Manual".into(),
        SampleOrigin::Generated {},
        MidiNote::new(60)?,
    )?)?;
    let snap = song.core.snapshot();
    let map = &snap.document().data().sampling.maps()[0];
    let regions = markers.regions()?;
    let edit = distribute::slice_regions(
        &snap,
        map.id(),
        map.zones()[0].id(),
        MidiNote::new(48)?,
        regions.clone(),
    )?;
    song.apply_all(edit)?;
    let committed = song.core.snapshot();
    let zones = committed.document().data().sampling.maps()[0].zones();
    assert_eq!(zones.len(), 4);
    assert_eq!(zones[0].settings().region(), region(0, 20_400)?);
    assert_eq!(zones[1].settings().region(), region(20_400, 46_200)?);
    assert_eq!(zones[2].settings().region(), region(46_200, 72_000)?);
    assert_eq!(zones[3].settings().region(), region(72_000, 96_000)?);

    // Removing all markers forbids destructive single-zone commit (Codex M6).
    while !markers.boundaries().is_empty() {
        markers.remove_boundary(0)?;
    }
    assert!(
        distribute::slice_regions(
            &snap,
            map.id(),
            map.zones()[0].id(),
            MidiNote::new(48)?,
            markers.regions()?,
        )
        .is_err()
    );

    // Stale draft check refuses commit once the zone has changed (Codex H3 + Claude M3).
    let original_zone = map.zones()[0];
    let original_pcm = snap.document().data().sampling.samples()[0].pcm();
    assert!(distribute::verify_slice_target(&snap, map.id(), original_zone, original_pcm).is_ok());
    assert!(
        distribute::verify_slice_target(&committed, map.id(), original_zone, original_pcm).is_err()
    );
    Ok(())
}
