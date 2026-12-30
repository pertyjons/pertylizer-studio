//! Exercise the same streaming renderer as Studio's arrangement transport.
use super::*;
use crate::{
    app::phrase::Bar,
    song::{SaveOutcome, Song},
};
use perty_core::units::DeviceSampleRate;
use perty_project::{
    authoring::{
        operations::{HistoryDirection, ProjectOperation},
        revision::ProjectSnapshot,
    },
    automation::SongTick,
    timeline::Placement,
};
use perty_render::owned_patch::jobs::{ArrangementPlayback, ReplaceAttempt, ReplacementStatus};

fn audio(song: &Song, start: SongTick) -> Result<Vec<f32>, crate::document::Error> {
    let mut playback =
        ArrangementPlayback::prepare(&song.core.snapshot(), DeviceSampleRate::DVD_QUALITY)?;
    playback.seek(start)?;
    let mut block = [0.; 1024];
    let mut audio = Vec::new();
    for _ in 0..96 {
        let progress = playback.render(&mut block, false)?;
        if progress.position >= start {
            audio.extend_from_slice(&block);
        }
    }
    assert!(audio.iter().all(|v| v.is_finite()));
    assert!(audio.iter().any(|v| v.abs() > 1e-4));
    Ok(audio)
}

#[test]
fn note_grid_labs_render_parameter_and_cable_edits() -> TestResult {
    for mut song in [
        Song::note_grid_lab().map_err(app_error)?,
        Song::note_fx_lab().map_err(app_error)?,
    ] {
        let snap = song.core.snapshot();
        let data = snap.document().data();
        let (graph, node, path, value) = data
            .note_graphs
            .iter()
            .find_map(|g| {
                if g.edges.len() != 1 {
                    return None;
                }
                g.nodes.iter().find_map(|node| match node.config {
                    NoteGridConfig::Ratchet { .. } => Some((g, node.id, "/count", "2")),
                    NoteGridConfig::Chord { .. } => {
                        Some((g, node.id, "/intervals", "[0,7,12,0,0,0,0,0]"))
                    }
                    _ => None,
                })
            })
            .ok_or("Missing processor chain")?;
        let pattern = data
            .patterns
            .iter()
            .find(|p| p.note_graph == Some(graph.id))
            .ok_or("Missing binding")?;
        let start = data
            .placements
            .iter()
            .find_map(|p| match p {
                Placement::Pattern(p) if p.pattern == pattern.id => Some(p.start),
                _ => None,
            })
            .ok_or("Unplaced pattern")?;
        assert_eq!(
            Bar::grid(&snap, pattern.id)?.notes.len(),
            pattern.notes.len()
        );
        assert!(Bar::read(&snap, pattern.id).is_ok());
        let original = audio(&song, start).map_err(app_error)?;
        song.write_module_field(snap.revision().expected(), node, path, value)
            .map_err(app_error)?;
        let edited = audio(&song, start).map_err(app_error)?;
        assert!(edited != original, "{path} did not affect playback");
        song.apply(ProjectOperation::Grid(GridEdit::Disconnect {
            graph: graph.id,
            edge: graph.edges[0].id,
        }))
        .map_err(app_error)?;
        let disconnected = audio(&song, start).map_err(app_error)?;
        assert!(
            disconnected != edited,
            "Disconnect did not affect playback for {path}"
        );
        for (direction, expected) in [
            (HistoryDirection::Undo, &edited),
            (HistoryDirection::Undo, &original),
            (HistoryDirection::Redo, &edited),
            (HistoryDirection::Redo, &disconnected),
        ] {
            song.core
                .change_history(song.core.snapshot().revision().expected(), direction)
                .map_err(app_error)?;
            assert!(
                &audio(&song, start).map_err(app_error)? == expected,
                "History playback mismatch for {path}"
            );
        }
        let dir = tempfile::tempdir()?;
        let file = dir.path().join("notes.ptz.zip");
        assert!(matches!(
            song.save_native(&file).map_err(app_error)?,
            SaveOutcome::Durable
        ));
        let reopened = Song::open_native(&file).map_err(app_error)?;
        assert_eq!(
            song.core.snapshot().document(),
            reopened.core.snapshot().document()
        );
        assert!(audio(&reopened, start).map_err(app_error)? == disconnected);
    }
    Ok(())
}

/// The tracks of the lab share an instrument, and each Mod Grid changes the bar where its
/// track plays.
#[test]
fn mod_grid_lab_plays_every_grid() -> TestResult {
    let song = Song::mod_grid_lab().map_err(app_error)?;
    let snap = song.core.snapshot();
    let data = snap.document().data();
    assert_eq!(data.instruments.len(), 1);
    assert_eq!(data.mod_grids.len(), 3);
    for grid in &data.mod_grids {
        let [track] = grid.data().assigned_tracks.as_slice() else {
            return Err("Expected one track".into());
        };
        let start = data
            .placements
            .iter()
            .find_map(|p| match p {
                Placement::Pattern(p) if p.track == *track => Some(p.start),
                _ => None,
            })
            .ok_or("Unplaced track")?;
        let mut still = snap.document().candidate();
        still
            .mod_grids
            .retain(|other| other.data().id != grid.data().id);
        still
            .editor
            .layouts
            .retain(|layout| layout.scope.graph() != Some(grid.data().id));
        let still = Song::of(still).map_err(app_error)?;
        let (moved, still) = (
            audio(&song, start).map_err(app_error)?,
            audio(&still, start).map_err(app_error)?,
        );
        let most = (moved.iter().zip(&still)).fold(0_f32, |most, (a, b)| most.max((a - b).abs()));
        assert!(most > 1e-3, "{}: {most}", grid.data().name);
    }
    Ok(())
}

/// An edit restarts notes, but the LFOs of Mod Grids keep their place in the song.
#[test]
fn an_edit_while_playing_leaves_the_grid_lfos_running() -> TestResult {
    let song = Song::mod_grid_lab().map_err(app_error)?;
    let mut data = song.core.snapshot().document().candidate();
    let track = data.mod_grids[2].data().assigned_tracks[0];
    // An edit also deals the voices of the shared instrument anew. Only one track has
    // notes, so that this changes nothing.
    let played: Vec<_> = (data.placements.iter())
        .filter_map(|p| match p {
            Placement::Pattern(p) if p.track == track => Some(p.pattern),
            _ => None,
        })
        .collect();
    for pattern in &mut data.patterns {
        if !played.contains(&pattern.id) {
            pattern.notes.clear();
            pattern.note_order.clear();
        }
    }
    data.editor.note_lanes.clear();
    let song = Song::of(data).map_err(app_error)?;
    let snap = song.core.snapshot();
    let data = snap.document().data();
    let (start, end) = (data.placements.iter())
        .find_map(|p| match p {
            Placement::Pattern(p) if p.track == track => {
                let beat = |n| SongTick::new(p.start.as_u64() + SongTick::TICKS_PER_QUARTER * n);
                // The edit cuts the last note before this track, so its tail is left out.
                Some((beat(1), beat(4)))
            }
            _ => None,
        })
        .ok_or("Unplaced track")?;
    // Without the first grid, the nodes of the last one have new numbers in the plan.
    let mut fewer = snap.document().candidate();
    let removed = fewer.mod_grids.remove(0).data().id;
    fewer
        .editor
        .layouts
        .retain(|layout| layout.scope.graph() != Some(removed));
    let fewer = Song::of(fewer).map_err(app_error)?.core.snapshot();

    let play = |edit: Option<&ProjectSnapshot>| -> Result<Vec<f32>, crate::document::Error> {
        let mut playback = ArrangementPlayback::prepare(&snap, DeviceSampleRate::DVD_QUALITY)?;
        let mut block = [0.; 512];
        let mut heard = Vec::new();
        let mut installed = false;
        for at in 0.. {
            if at == 100
                && let Some(edit) = edit
            {
                let queued = playback.replace_running(edit, &Default::default())?;
                assert_eq!(queued, ReplaceAttempt::Queued);
            }
            let progress = playback.render(&mut block, false)?;
            installed |= progress.replacement == Some(ReplacementStatus::Installed);
            if progress.position >= end || progress.finished {
                break;
            }
            if progress.position >= start {
                heard.extend_from_slice(&block);
            }
        }
        assert_eq!(installed, edit.is_some());
        Ok(heard)
    };
    let kept = play(None).map_err(app_error)?;
    assert!(kept.iter().any(|v| v.abs() > 0.01));
    for edit in [&snap, &fewer] {
        let edited = play(Some(edit)).map_err(app_error)?;
        assert_eq!(edited.len(), kept.len());
        let most = (edited.iter().zip(&kept)).fold(0_f32, |most, (a, b)| most.max((a - b).abs()));
        // Fresh voices can differ slightly in the attack. A restarted LFO gives 0.015.
        assert!(most < 1e-3, "the edit changed the sound by {most}");
    }
    Ok(())
}
