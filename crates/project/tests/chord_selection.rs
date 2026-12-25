//! Chord bank/selection proposal: storage is separate from finite active work.
#[path = "support/note_rack_fixture.rs"]
mod note_rack_fixture;

use perty_project::{
    authoring::{
        copy::{CopyByteCount, CopyChoiceCount, CopyEntityCount, CopyLimits},
        note_rack::{NoteRackDraft, NoteRackStage},
        revision::{
            DocumentRevisionOwner, OpenInstanceCount, OpenInstanceRegistry, SnapshotEffect,
        },
    },
    document::{DocumentError, ProjectCandidate, ProjectDocument},
    note_grid::*,
    note_sources::NoteSourceCount,
    note_transforms::{
        NoteMaterialCount, NoteTransformError, NoteTransformLimits, NoteTransformWork,
        PreparedNoteTransforms,
    },
    occurrence::{
        EmissionOrdinal, EmissionRole, EmissionStep, NoteHost, OccurrenceError, PlacementPass,
        TransportPass,
    },
};
use serde_json::{Value, json};

fn config(bank: &[i8], selection: Value, strum: u64) -> NoteGridConfig {
    serde_json::from_value(
        json!({"chord":{"intervals":bank,"selection":selection,"strum":strum,"direction":"up"}}),
    )
    .unwrap()
}
fn limits() -> NoteTransformLimits {
    NoteTransformLimits {
        graph: NoteGridAnalysisLimits {
            nodes: 128.try_into().unwrap(),
            edges: 128.try_into().unwrap(),
        },
        sources: NoteSourceCount::new(128),
        material: NoteMaterialCount::new(256),
        work: NoteTransformWork::new(4096),
    }
}
fn open(config: NoteGridConfig) -> (OpenInstanceRegistry, DocumentRevisionOwner) {
    let (candidate, assets) = note_rack_fixture::fixture();
    let mut registry = OpenInstanceRegistry::new(OpenInstanceCount::new(8));
    let mut owner = registry
        .open_with(candidate, assets, |bytes| {
            bytes.fill(1);
            Ok(())
        })
        .unwrap();
    let before = owner.snapshot();
    let pattern = before.document().data().patterns[0].id;
    let draft = NoteRackDraft {
        name: "Bank".into(),
        description: "No discarded tail".into(),
        color: None,
        stages: vec![NoteRackStage {
            description: "Selection".into(),
            config,
        }],
    };
    let prepared = owner
        .prepare_pattern_note_rack(before.revision().expected(), pattern, draft, limits().graph)
        .unwrap();
    assert_eq!(
        owner.commit(prepared).unwrap().effect(),
        SnapshotEffect::Published
    );
    (registry, owner)
}
fn prepare(document: &ProjectDocument) -> Result<PreparedNoteTransforms, NoteTransformError> {
    document.prepare_note_transforms(
        document.data().placements[0].id(),
        PlacementPass::new(0),
        TransportPass::new(0),
        limits(),
    )
}
fn pitches(document: &ProjectDocument) -> Vec<u8> {
    prepare(document)
        .unwrap()
        .notes()
        .iter()
        .map(|note| note.pitch().as_u8())
        .collect()
}
fn stored(document: &ProjectDocument) -> &NoteGridConfig {
    &document.data().note_graphs[0].nodes[0].config
}
fn replace_selection(document: &ProjectDocument, selection: ChordSelection) -> ProjectCandidate {
    let mut candidate = document.candidate();
    let NoteGridConfig::Chord {
        selection: current, ..
    } = &mut candidate.note_graphs[0].nodes[0].config
    else {
        panic!()
    };
    *current = selection;
    candidate
}

#[test]
fn every_v1_raw_count_keeps_the_complete_bank_and_selects_only_its_live_prefix() {
    let bank = [0, 4, 7, 11, -12, -5, 12, 19];
    for raw in 0_u8..=u8::MAX {
        let (_, owner) = open(config(&bank, json!({"prefix":raw}), 0));
        let snapshot = owner.snapshot();
        let document = snapshot.document();
        let saved = serde_json::to_vec(document).unwrap();
        let restored = serde_json::from_slice::<ProjectCandidate>(&saved)
            .unwrap()
            .validate(snapshot.assets())
            .unwrap();
        assert_eq!(&restored, document);
        let value = serde_json::to_value(stored(&restored)).unwrap();
        assert_eq!(value["chord"]["intervals"], json!(bank));
        assert_eq!(value["chord"]["selection"]["prefix"], json!(raw));
        let expected: Vec<_> = bank[..usize::from(raw).min(bank.len())]
            .iter()
            .map(|offset| u8::try_from(60 + i16::from(*offset)).unwrap())
            .collect();
        assert_eq!(pitches(&restored), expected, "raw count {raw}");
        let emitted = prepare(&restored).unwrap();
        for (index, note) in emitted.notes().iter().enumerate() {
            assert!(
                matches!(note.occurrence().path().last(),Some(EmissionStep::Node {role:EmissionRole::ChordTone(ordinal),..}) if usize::try_from(ordinal.get()).unwrap()==index)
            );
        }
    }
}

#[test]
fn selection_is_required_closed_and_integer_checked_including_old_root_rejection() {
    let valid = json!({"chord":{"intervals":[0,4,127],"selection":{"prefix":1},"strum":0,"direction":"up"}});
    for selection in [
        Value::Null,
        json!(1),
        json!("All"),
        json!({"prefix":-1}),
        json!({"prefix":1.5}),
        json!({"prefix":1.0}),
        json!({"prefix":true}),
        json!({"prefix":"1"}),
        json!({"prefix":u64::from(u32::MAX)+1}),
        json!({"prefix":1,"all":null}),
        json!({"other":1}),
    ] {
        let mut bad = valid.clone();
        bad["chord"]["selection"] = selection;
        assert!(
            serde_json::from_str::<NoteGridConfig>(&bad.to_string()).is_err(),
            "{bad}"
        );
    }
    let mut old = valid.clone();
    old["chord"].as_object_mut().unwrap().remove("selection");
    let error = serde_json::from_str::<NoteGridNode>(
        &json!({"id":"99","description":"Old","config":old}).to_string(),
    )
    .unwrap_err()
    .to_string();
    assert!(
        error.contains("note node 99:") && error.contains("missing field `selection`"),
        "{error}"
    );
    let (_, owner) = open(serde_json::from_value(valid).unwrap());
    let snapshot = owner.snapshot();
    let mut root = serde_json::to_value(snapshot.document()).unwrap();
    let expected_context = format!(
        "note node {}:",
        root["note_graphs"][0]["nodes"][0]["id"].as_str().unwrap()
    );
    root["note_graphs"][0]["nodes"][0]["config"]["chord"]
        .as_object_mut()
        .unwrap()
        .remove("selection");
    let root_error = serde_json::from_str::<ProjectCandidate>(&root.to_string())
        .unwrap_err()
        .to_string();
    assert!(
        root_error.contains(&expected_context) && root_error.contains("missing field `selection`"),
        "{root_error}"
    );
    for selection in [
        json!("all"),
        json!({"prefix":0}),
        json!({"prefix":u32::MAX}),
    ] {
        let value = config(&[], selection, 0);
        assert_eq!(
            serde_json::from_str::<NoteGridConfig>(&serde_json::to_string(&value).unwrap())
                .unwrap(),
            value
        );
    }
}

#[test]
fn inactive_tail_does_not_charge_live_fanout_work_pitch_or_span() {
    let mut bank = vec![0];
    bank.extend([127; 79]);
    let (_, owner) = open(config(&bank, json!({"prefix":1}), u64::MAX));
    let snapshot = owner.snapshot();
    assert_eq!(pitches(snapshot.document()), vec![60]);
    let (_, baseline) = open(config(&[0], json!({"prefix":1}), u64::MAX));
    assert_eq!(
        prepare(snapshot.document()).unwrap().work(),
        prepare(baseline.snapshot().document()).unwrap().work()
    );
    for (selection, required) in [
        (ChordSelection::All, 80),
        (ChordSelection::Prefix(ChordPrefixCount::new(9)), 9),
    ] {
        let mut candidate = replace_selection(snapshot.document(), selection);
        let NoteGridConfig::Chord { strum, .. } = &mut candidate.note_graphs[0].nodes[0].config
        else {
            panic!()
        };
        *strum = perty_project::notes::TickSpan::new(0);
        let document = candidate.validate(snapshot.assets()).unwrap();
        assert!(
            matches!(prepare(&document),Err(NoteTransformError::FanOut {required:count,capacity,..}) if count.get()==required&&capacity.get()==8)
        );
    }
    let candidate = replace_selection(
        snapshot.document(),
        ChordSelection::Prefix(ChordPrefixCount::new(3)),
    );
    assert!(
        matches!(candidate.validate(snapshot.assets()),Err(DocumentError::NoteGrid(NoteGridDataError::Node {cause,..})) if *cause==NoteGridDataError::Span)
    );
}

#[test]
fn zero_empty_and_oversized_prefixes_keep_their_stored_intent() {
    for (bank, selection, expected) in [
        (vec![0, 127, -128], json!({"prefix":0}), vec![]),
        (vec![], json!({"prefix":u32::MAX}), vec![]),
        (vec![], json!("all"), vec![]),
        (vec![0, 7], json!({"prefix":u32::MAX}), vec![60, 67]),
    ] {
        let (_, owner) = open(config(&bank, selection.clone(), 0));
        let snapshot = owner.snapshot();
        assert_eq!(pitches(snapshot.document()), expected);
        let saved = serde_json::to_value(stored(snapshot.document())).unwrap();
        assert_eq!(saved["chord"]["selection"], selection);
        assert_eq!(saved["chord"]["intervals"], json!(bank));
    }
}

#[test]
fn inactive_ordinals_refuse_and_activation_keeps_pitch_and_span_checks() {
    let (_, owner) = open(config(&[0, 127, 1], json!({"prefix":1}), 0));
    let snapshot = owner.snapshot();
    let document = snapshot.document();
    let data = document.data();
    let pattern = &data.patterns[0];
    let node = data.note_graphs[0].nodes[0].id;
    let source = document
        .note_occurrence(
            data.placements[0].id(),
            pattern.notes[0].id,
            PlacementPass::new(0),
            TransportPass::new(0),
        )
        .unwrap();
    let step = |ordinal| EmissionStep::Node {
        host: NoteHost::Pattern(pattern.id),
        node,
        role: EmissionRole::ChordTone(EmissionOrdinal::new(ordinal)),
    };
    assert!(document.append_note_emission(&source, step(0)).is_ok());
    assert_eq!(
        document.append_note_emission(&source, step(1)),
        Err(OccurrenceError::Ordinal)
    );
    let activated = replace_selection(document, ChordSelection::Prefix(ChordPrefixCount::new(2)))
        .validate(snapshot.assets())
        .unwrap();
    assert!(activated.append_note_emission(&source, step(1)).is_ok());
    assert!(matches!(
        prepare(&activated),
        Err(NoteTransformError::Pitch { .. })
    ));
}

#[test]
fn strum_sorts_only_live_tones_and_keeps_original_bank_ordinals() {
    let mut cfg = config(&[7, 0, 4, 127, -128, 99, -99, 1], json!({"prefix":3}), 2);
    let NoteGridConfig::Chord { direction, .. } = &mut cfg else {
        panic!()
    };
    *direction = StrumDirection::Down;
    let (_, owner) = open(cfg);
    let snapshot = owner.snapshot();
    let prepared = prepare(snapshot.document()).unwrap();
    assert_eq!(
        prepared
            .notes()
            .iter()
            .map(|note| note.pitch().as_u8())
            .collect::<Vec<_>>(),
        vec![67, 64, 60]
    );
    assert_eq!(
        prepared
            .notes()
            .iter()
            .map(|note| note.onset().get())
            .collect::<Vec<_>>(),
        vec![0, 2, 4]
    );
    let ordinals: Vec<_> = prepared
        .notes()
        .iter()
        .map(|note| match note.occurrence().path().last().unwrap() {
            EmissionStep::Node {
                role: EmissionRole::ChordTone(index),
                ..
            } => index.get(),
            _ => panic!(),
        })
        .collect();
    assert_eq!(ordinals, vec![0, 2, 1]);
}

#[test]
fn whole_independent_copy_retains_raw_selection_and_inactive_values() {
    for (bank, raw, expected) in [
        ([0, 4, 7, 127, -128, 42, -99, 1], 2_u32, vec![60, 64]),
        (
            [0, 4, 7, 11, -12, -5, 12, 19],
            255_u32,
            vec![60, 64, 67, 71, 48, 55, 72, 79],
        ),
    ] {
        let (mut registry, owner) = open(config(&bank, json!({"prefix":raw}), 0));
        let source = owner.snapshot();
        let limits = CopyLimits {
            selected_entities: CopyEntityCount::new(128),
            binding_choices: CopyChoiceCount::new(128),
            captured_document_bytes: CopyByteCount::new(1_000_000),
            prepared_document_bytes: CopyByteCount::new(1_000_000),
            referenced_asset_bytes: CopyByteCount::new(1_000_000),
        };
        let copied = registry
            .copy_independent_with(
                source.clone(),
                &[],
                limits,
                |bytes| {
                    bytes.fill(99);
                    Ok(())
                },
                |bytes| {
                    bytes.fill(2);
                    Ok(())
                },
            )
            .unwrap();
        let snapshot = copied.snapshot();
        assert_ne!(
            snapshot.document().data().allocation.namespace(),
            source.document().data().allocation.namespace()
        );
        assert_eq!(stored(snapshot.document()), stored(source.document()));
        assert_eq!(pitches(snapshot.document()), expected);
        assert!(owner.is_current(&source));
    }
}
