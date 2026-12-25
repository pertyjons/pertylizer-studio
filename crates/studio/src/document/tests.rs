mod loop_take;
use super::*;
use crate::song::Song;

#[test]
fn history_reclaims_applied_entries_under_byte_pressure() -> Result<(), Error> {
    let mut song = Song::connection_lab()?;
    let (_, node, _) = song
        .parameter_nodes()?
        .into_iter()
        .find(|(_, _, kind)| kind == "envelope")
        .ok_or("envelope")?;
    let charge = song.core.snapshot().retained_storage_bytes()?.as_u64();
    let base = song
        .core
        .workspace
        .files
        .borrow()
        .application(&song.core.id)?
        .retained_history_bytes()
        .ok_or("history charge")?
        .as_u64();
    let target = HistoryByteCount::new(base + 3 * charge);
    for attack in ["1.25", "2.25", "3.25"] {
        song.write_field_json(
            song.core.snapshot().revision().expected(),
            node,
            "/attack",
            attack,
        )?;
        reclaim(&song.core, target)?;
        assert_eq!(song.core.history_len()?, 1);
    }
    let expected = song.core.snapshot().revision().expected();
    song.core.change_history(expected, HistoryDirection::Undo)?;
    assert_eq!(song.read_field(node, "/attack")?["native_value"], 2.25);
    assert!(song.can_redo()?);
    Ok(())
}
#[test]
fn history_refusal_keeps_the_applied_prefix() -> Result<(), Error> {
    let mut song = Song::connection_lab()?;
    let (_, node, _) = song
        .parameter_nodes()?
        .into_iter()
        .find(|(_, _, kind)| kind == "envelope")
        .ok_or("envelope")?;
    let charge = song.core.snapshot().retained_storage_bytes()?.as_u64();
    let base = song
        .core
        .workspace
        .files
        .borrow()
        .application(&song.core.id)?
        .retained_history_bytes()
        .ok_or("history charge")?
        .as_u64();
    let mut limits = Workspace::limits()?;
    limits.application.history_bytes = HistoryByteCount::new(base + 3 * charge);
    let temp = tempfile::tempdir()?;
    let root = NativeRecoveryRoot::new(temp.path().join("test-cache"))?;
    let workspace = Workspace::from_files(NativeProjectFiles::guarded(limits, root)?);
    song.core = workspace.detached(LoadedProject::new(
        serde_json::from_value(Song::fixture()?)?,
        Default::default(),
    )?)?;
    song.write_field_json(
        song.core.snapshot().revision().expected(),
        node,
        "/attack",
        "1.25",
    )?;
    let before = song.core.snapshot().revision();
    assert!(
        song.write_field_json(before.expected(), node, "/attack", "2.25")
            .is_err()
    );
    assert_eq!(song.core.snapshot().revision(), before);
    assert_eq!(song.core.history_position()?.get(), 1);
    Ok(())
}
