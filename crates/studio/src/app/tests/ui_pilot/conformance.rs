//! Compare complete fixture content, including undo/redo, across fresh owners.
//! Only the Studio paths mount widgets. No endpoint or file is opened.
use super::*;
use crate::{document::Error, song::Song};
use perty_project::{
    authoring::operations::{
        AffectedReference, CompileImpact, DiagnosticPath, HistoryDirection, OperationEffect,
        OperationPosition,
    },
    format::{FormatReadLimits, PublicationId, encode_envelope},
    identity_table::EntityIdentity,
};

fn checked<T>(result: Result<T, Error>) -> Checked<T> {
    result.map_err(|error| error as Box<dyn std::error::Error>)
}

// Compare all canonical bytes with the same synthetic publication marker.
// No digest collisions and no comparison of host-specific revision tokens.
fn content(song: &Song) -> Checked<String> {
    let snapshot = song.core.snapshot();
    assert_eq!(snapshot.assets().iter().count(), 0);
    Ok(encode_envelope(
        snapshot.document(),
        snapshot.assets(),
        PublicationId::from([7; 32]),
        FormatReadLimits::DEFAULT,
    )?)
}

fn outcome(song: &Song, node: NodeId) -> Checked<(Vec<AffectedReference>, CompileImpact)> {
    let result = song
        .core
        .last_operation
        .as_ref()
        .ok_or("Missing operation")?;
    assert_eq!(result.effect(), OperationEffect::Complete);
    assert!(result.diagnostics().is_empty());
    assert!(result.created().is_empty());
    assert!(
        result
            .affected()
            .contains(&AffectedReference::Entity(EntityIdentity::of(node)))
    );
    assert_ne!(result.base_revision(), result.result_revision());
    assert_eq!(result.result_revision(), song.core.snapshot().revision());
    assert_eq!(checked(song.core.history_len())?, 1);
    assert_eq!(checked(song.core.history_position())?.get(), 1);
    Ok((result.affected().to_vec(), result.compile_impact()))
}

fn history(song: &mut Song, direction: HistoryDirection) -> TestResult {
    let before = song.core.snapshot().revision();
    checked(song.core.change_history(before.expected(), direction))?;
    assert_ne!(before, song.core.snapshot().revision());
    Ok(())
}

#[derive(Clone, Copy)]
enum Route {
    Card,
    Inspector,
    Direct,
}

#[test]
fn same_edit_from_card_inspector_studio_and_windowless_owner() -> TestResult {
    let mut music = checked(Song::connection_lab())?;
    let (_, node, _) = checked(music.parameter_nodes())?
        .into_iter()
        .find(|(_, id, kind)| id.as_u64() == 42 && kind == "oscillator")
        .ok_or("Missing oscillator")?;
    let initial = content(&music)?;
    let first = music.core.snapshot().revision();
    assert_eq!(
        checked(music.read_field(node, "/frequency"))?["native_value"],
        440.
    );
    checked(music.write_field_json(first.expected(), node, "/frequency", "512.5"))?;
    let changed = content(&music)?;
    assert_ne!(initial, changed);
    let expected = outcome(&music, node)?;
    assert_eq!(
        checked(music.read_field(node, "/frequency"))?["native_value"],
        512.5
    );
    history(&mut music, HistoryDirection::Undo)?;
    assert_eq!(content(&music)?, initial);
    history(&mut music, HistoryDirection::Redo)?;
    assert_eq!(content(&music)?, changed);

    for route in [Route::Card, Route::Inspector, Route::Direct] {
        let mut lab = Lab::new()?;
        lab.inspect_module()?;
        let before = lab.owner.borrow().core.snapshot().revision();
        assert_eq!(content(&lab.owner.borrow())?, initial);
        match route {
            Route::Direct => {
                checked(crate::mcp::write_for_test(
                    lab.owner.clone(),
                    node,
                    "/frequency",
                    "512.5",
                ))?;
                Driver::new(&mut lab.ui).settle()?;
            }
            _ => {
                let widget = if matches!(route, Route::Inspector) {
                    lab.inspector_frequency()?
                } else {
                    lab.frequency()?
                };
                inspection::editing::enter(&mut lab, widget)?;
            }
        }
        lab.check("512.5")?;
        assert_ne!(before, lab.owner.borrow().core.snapshot().revision());
        assert_eq!(content(&lab.owner.borrow())?, changed);
        assert_eq!(outcome(&lab.owner.borrow(), node)?, expected);
        let warning = lab
            .owner
            .borrow()
            .history_warning
            .clone()
            .ok_or("History feedback")?;
        assert!(warning.get()?.is_empty());
        for (chord, value, canonical, position) in [
            (KeyChord::primary('z'), "440", &initial, 0),
            (KeyChord::primary('z').shifted(), "512.5", &changed, 1),
        ] {
            lab.ui.focus(&lab.tree()?)?;
            let mut driver = Driver::new(&mut lab.ui);
            driver.chord(chord, KeyCode::KeyZ)?;
            driver.settle()?;
            lab.check(value)?;
            let song = lab.owner.borrow();
            assert_eq!(checked(song.core.history_position())?.get(), position);
            assert_eq!(&content(&song)?, canonical);
        }
        if matches!(route, Route::Inspector) {
            checked(crate::mcp::write_for_test(
                lab.owner.clone(),
                node,
                "/frequency",
                "375",
            ))?;
            Driver::new(&mut lab.ui).settle()?;
            lab.check("375")?;
        }
    }
    Ok(())
}

#[test]
fn rejected_batch_keeps_the_redo_branch_and_never_publishes_a_prefix() -> TestResult {
    let mut song = checked(Song::connection_lab())?;
    let node = NodeId::try_from(42_u64)?;
    let initial = content(&song)?;
    let base = song.core.snapshot().revision();
    let mut fields = [
        ("/frequency".into(), "512.5".into()),
        ("/phase".into(), "0.25".into()),
    ];
    checked(song.write_fields_json(base.expected(), node, &fields))?;
    let changed = content(&song)?;
    assert_eq!(
        checked(song.read_field(node, "/frequency"))?["native_value"],
        512.5
    );
    assert_eq!(
        checked(song.read_field(node, "/phase"))?["native_value"],
        0.25
    );
    assert_eq!(checked(song.core.history_len())?, 1);
    history(&mut song, HistoryDirection::Undo)?;
    let restored = song.core.snapshot().revision();
    let redo = checked(song.core.next_redo())?.ok_or("Missing redo")?;
    assert!(
        song.write_field_json(base.expected(), node, "/frequency", "375")
            .is_err()
    );
    assert!(
        song.write_fields_json(base.expected(), node, &fields)
            .is_err()
    );
    // Valid JSON and a known path reach the actual atomic edit. Only the
    // second field fails domain decoding, after the first was prepared.
    fields[1].1 = "null".into();
    let error = song
        .write_fields_json(restored.expected(), node, &fields)
        .unwrap_err();
    let Some(perty_files::native_project::NativeServiceError::IncompleteEdit(diagnostics)) =
        error.downcast_ref()
    else {
        return Err(error);
    };
    assert_eq!(diagnostics.len(), 1);
    assert_eq!(
        diagnostics[0].path,
        DiagnosticPath::Operation(OperationPosition::new(1))
    );
    assert_eq!(song.core.snapshot().revision(), restored);
    assert_eq!(content(&song)?, initial);
    assert_eq!(checked(song.core.history_position())?.get(), 0);
    assert_eq!(checked(song.core.next_redo())?, Some(redo));
    history(&mut song, HistoryDirection::Redo)?;
    assert_eq!(content(&song)?, changed);
    Ok(())
}
