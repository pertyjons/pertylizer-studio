use super::*;
use crate::song::Song;

#[test]
fn studio_recovers_its_own_edited_document_after_loss_of_the_workspace() -> Result<(), Error> {
    let dir = tempfile::tempdir()?;
    let cache = dir.path().join("recovery");
    let manual = dir.path().join("original.ptz.zip");
    let saved = Song::connection_lab()?;
    assert!(matches!(
        saved.save_native(&manual)?,
        crate::song::SaveOutcome::Durable
    ));
    let workspace = || -> Result<Workspace, Error> {
        Workspace::for_cache(NativeRecoveryRoot::new(cache.clone())?)
    };
    let expected = {
        let first = workspace()?;
        let mut song = Song::open_in(&manual, &first)?;
        let (_, node, _) = song
            .parameter_nodes()?
            .into_iter()
            .find(|(_, _, variant)| variant == "envelope")
            .ok_or("Missing envelope")?;
        song.write_field_json(
            song.core.snapshot().revision().expected(),
            node,
            "/attack",
            "12.5",
        )?;
        let snapshot = song.core.snapshot();
        let receipt = song
            .core
            .save(snapshot.revision().expected(), SaveIntent::Autosave)?;
        assert_eq!(receipt.kind, SavePublicationKind::Autosave);
        assert!(song.has_unsaved_changes()?);
        snapshot
    };
    let next = workspace()?;
    let reopened = Song::open_in(&manual, &next)?;
    assert!(next.find_recovery()?.contains("Selected recovery"));
    let (document, warning) = next.recover(&reopened.core.id, RecoveryOpenMode::Reconnect)?;
    assert!(warning.is_none());
    assert!(
        document
            .save(document.snapshot().revision().expected(), SaveIntent::Save)
            .is_err()
    );
    let _retired = reopened.core.close_intent()?.finish()?;
    assert_ne!(
        document.snapshot().revision().instance(),
        expected.revision().instance()
    );
    assert_eq!(document.snapshot().document(), expected.document());
    assert_eq!(document.active_path()?.as_deref(), Some(manual.as_path()));
    assert_ne!(document.observed()?.dirty, DirtyState::Clean);
    let receipt = document.save(document.snapshot().revision().expected(), SaveIntent::Save)?;
    assert!(receipt.publication.is_some());
    assert_eq!(document.observed()?.dirty, DirtyState::Clean);
    Ok(())
}
