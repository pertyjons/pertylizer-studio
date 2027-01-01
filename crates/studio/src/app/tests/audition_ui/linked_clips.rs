use super::*;

#[test]
fn arrange_two_instruments_with_links_and_an_independent_copy() -> TestResult {
    use crate::app::{
        arrangement,
        preview::Workspace,
        roll,
        workspace::{Editor, Visit},
    };
    use perty_project::timeline::Placement;
    let dir = tempfile::tempdir()?;
    // The second note has a stored voice in Tracker, which the copy keeps.
    let song = arrangement::lab().map_err(app_error)?;
    let mut data = song.core.snapshot().document().candidate();
    let lane = perty_project::editor::VoiceLaneIndex::new(2);
    data.editor
        .note_lanes
        .push(perty_project::editor::NoteLaneIntent {
            note: data.patterns[0].note_order[1],
            lane,
        });
    let mut lab = Lab::mount_at(
        crate::song::Song::of(data).map_err(app_error)?,
        Some(dir.path().join("song.ptz.zip")),
    )?;
    lab.session.nav.show(
        &mut lab.ui,
        Editor::Preview(Workspace::Arrangement),
        Visit::Open,
    )?;
    Driver::new(&mut lab.ui).settle()?;
    let bounds = |lab: &Lab, key: &str| -> Result<pert_ui::Rect, Box<dyn std::error::Error>> {
        let id = lab.ui.find_descendant(&lab.root, key)?.ok_or("editor")?;
        Ok(lab.ui.bounds(&id)?.ok_or("bounds")?)
    };
    let r = bounds(&lab, "timeline")?;
    let click = |lab: &mut Lab, x: f32, y: f32| -> TestResult {
        let point = Point::new(
            r.x() + arrangement::LEFT + x * (r.width() - arrangement::LEFT) / 4.,
            r.y() + arrangement::TOP + y * (r.height() - arrangement::TOP) / 2.,
        )?;
        pointer(
            &mut lab.ui,
            point,
            PointerKind::Press(PointerButton::Primary),
        )?;
        pointer(
            &mut lab.ui,
            point,
            PointerKind::Release(PointerButton::Primary),
        )?;
        Driver::new(&mut lab.ui).settle()?;
        Ok(())
    };
    click(&mut lab, 0.5, 0.5)?;
    click(&mut lab, 1.5, 0.5)?;
    assert_eq!(lab.snapshot().document().data().placements.len(), 2);
    lab.click("independent")?;
    click(&mut lab, 2.5, 0.5)?;
    let copied = lab.snapshot();
    assert_eq!(copied.document().data().patterns.len(), 3);
    lab.history(pert_ui::KeyChord::primary('z'))?;
    assert_eq!(lab.snapshot().document().data().patterns.len(), 2);
    assert_eq!(lab.snapshot().document().data().placements.len(), 2);
    lab.history(pert_ui::KeyChord::primary('z').shifted())?;
    assert_eq!(lab.snapshot().document(), copied.document());
    lab.click("independent")?;
    lab.click("cycle-pattern")?;
    click(&mut lab, 3.5, 1.5)?;
    let before = lab.snapshot();
    let data = before.document().data();
    let mut clips = data
        .placements
        .iter()
        .filter_map(|p| match p {
            Placement::Pattern(p) => Some(p),
            _ => None,
        })
        .collect::<Vec<_>>();
    clips.sort_by_key(|p| p.start);
    assert_eq!(clips.len(), 4);
    assert_eq!(clips[0].pattern, clips[1].pattern);
    assert_ne!(clips[0].pattern, clips[2].pattern);
    assert_ne!(clips[0].track, clips[3].track);
    assert_ne!(clips[0].pattern, clips[3].pattern);
    let source = data
        .patterns
        .iter()
        .find(|p| p.id == clips[0].pattern)
        .ok_or("source")?;
    let copy = data
        .patterns
        .iter()
        .find(|p| p.id == clips[2].pattern)
        .ok_or("copy")?;
    assert!(
        copy.notes
            .iter()
            .all(|n| !source.note_order.contains(&n.id))
    );
    assert_eq!(copy.note_order.len(), source.note_order.len());
    let voices = |pattern: &perty_project::patterns::Pattern| -> Vec<_> {
        let lanes = &data.editor.note_lanes;
        let order = pattern.note_order.iter();
        order
            .map(|id| lanes.iter().find(|l| l.note == *id).map(|l| l.lane))
            .collect()
    };
    assert_eq!(voices(copy), voices(source));
    assert_eq!(voices(copy)[1], Some(lane));
    let audio = arranged_audio(&lab).map_err(app_error)?;
    let checkpoints = std::cell::Cell::new(0);
    let cancelled = perty_render::owned_patch::jobs::ArrangementPreview::prepare(
        &before,
        perty_core::units::DeviceSampleRate::DVD_QUALITY,
        || {
            checkpoints.set(checkpoints.get() + 1);
            checkpoints.get() == 4
        },
    )?;
    assert!(cancelled.is_none());
    let preview = perty_render::owned_patch::jobs::ArrangementPreview::prepare(
        &before,
        perty_core::units::DeviceSampleRate::DVD_QUALITY,
        || false,
    )?
    .ok_or("cancelled preview")?;
    for bar in 0..4 {
        let frame = perty_engine::time::FrameCount::new(bar * 96_000);
        assert_eq!(
            preview.position(frame)?.as_u64(),
            bar * crate::app::phrase::BAR.as_u64()
        );
    }
    assert!(
        preview
            .stereo()
            .iter()
            .flatten()
            .flat_map(|sample| sample.to_le_bytes())
            .eq(audio.iter().copied())
    );
    click(&mut lab, 0.5, 0.5)?;
    let grid = bounds(&lab, "embedded-roll")?;
    let cell = |row: f32| {
        Point::new(
            grid.x() + roll::LEFT + 0.5 * (grid.width() - roll::LEFT) / 16.,
            grid.y() + roll::TOP + row * (grid.height() - roll::TOP) / 13.,
        )
    };
    pointer(
        &mut lab.ui,
        cell(12.5)?,
        PointerKind::Press(PointerButton::Primary),
    )?;
    pointer(&mut lab.ui, cell(9.5)?, PointerKind::Move)?;
    pointer(
        &mut lab.ui,
        cell(9.5)?,
        PointerKind::Release(PointerButton::Primary),
    )?;
    Driver::new(&mut lab.ui).settle()?;
    let after = lab.snapshot();
    assert_ne!(after.revision(), before.revision());
    assert!(after.document().data().patterns.contains(copy));
    let changed = arranged_audio(&lab).map_err(app_error)?;
    // 48 kHz, stereo f32, two seconds per bar. Compare the first note
    // after onset, excluding the previous bar's boundary.
    let bar = 96_000 * 8;
    for i in 0..4 {
        let range = i * bar + 8000..i * bar + 96000;
        assert!(audio[range.clone()].iter().any(|b| *b != 0));
        assert_eq!(audio[range.clone()] != changed[range], i < 2, "bar {i}");
    }
    // Room for every button. In a narrow window a click first closes the More menu.
    lab.ui.set_viewport(Viewport::new(1500., 820., 1.)?)?;
    Driver::new(&mut lab.ui).settle()?;
    lab.click("later")?;
    lab.click("remove-placement")?;
    assert_eq!(lab.revision(), after.revision(), "offscreen removal");
    lab.click("earlier")?;
    lab.click("remove-placement")?;
    assert_eq!(lab.snapshot().document().data().placements.len(), 3);
    assert_eq!(
        lab.snapshot().document().data().patterns,
        after.document().data().patterns
    );
    lab.history(pert_ui::KeyChord::primary('z'))?;
    crate::test_files::save_and_reopen(&mut lab.ui, &lab.root).map_err(app_error)?;
    lab.session = lab.commands.session()?;
    assert_ne!(lab.revision().instance(), after.revision().instance());
    assert_eq!(lab.snapshot().document(), after.document());
    Ok(())
}
