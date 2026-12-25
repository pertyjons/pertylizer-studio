//! Complete source-body accounting and frozen-algorithm comparisons.
use super::*;
use crate::canonical_test_fixture as fixture;
use crate::{authoring::AllocationAuthority, notes::ClipTick, values::PitchOffset};
use perty_core::Semitones;
fn setup() -> (
    crate::document::ProjectCandidate,
    crate::assets::CanonicalAssets,
    PlacementId,
) {
    let (mut data, assets) = fixture::fixture();
    let authority = AllocationAuthority::open(data.allocation.clone());
    let mut batch = authority.begin();
    let mut template = data.patterns[0].notes[0].clone();
    template.duration = None;
    template.legato = true;
    template.glide = Some(
        serde_json::from_str(r#"{"from":{"pitch":60},"time":30.0,"interpolation":"continuous"}"#)
            .unwrap(),
    );
    template.expression=Some(serde_json::from_str(r#"{"vibrato":{"depth":0.2,"rate":4.0,"delay":0.0,"shape":"sine"},"accent":1.1,"gate":0.7,"ghost":true,"probability":0.0}"#).unwrap());
    data.patterns[0].notes[0] = template.clone();
    for index in 1..3 {
        let mut note = template.clone();
        note.id = batch.allocate().unwrap();
        note.start = ClipTick::new(if index == 2 { 1200 } else { 0 });
        data.patterns[0].notes.push(note);
    }
    data.patterns[0].note_order = data.patterns[0].notes.iter().rev().map(|n| n.id).collect();
    data.allocation = batch.candidate_snapshot(&authority).unwrap();
    let placement = data.placements[0].id();
    (data, assets, placement)
}
fn prep(
    doc: &ProjectDocument,
    placement: PlacementId,
    capacity: NoteSourceCount,
    seeded: Option<&SelectedNoteIds>,
) -> Result<PreparedNoteSources, NoteSourceError> {
    doc.prepare_selected_sources(
        placement,
        PlacementPass::new(2),
        TransportPass::new(3),
        capacity,
        seeded,
    )
}
fn oracle(
    doc: &ProjectDocument,
    placement: PlacementId,
    capacity: NoteSourceCount,
    seeded: Option<&SelectedNoteIds>,
) -> Result<PreparedNoteSources, NoteSourceError> {
    let old = seeded.map(|ids| {
        ids.iter()
            .copied()
            .collect::<std::collections::BTreeSet<_>>()
    });
    original::prepare(
        doc,
        placement,
        PlacementPass::new(2),
        TransportPass::new(3),
        capacity,
        old.as_ref(),
    )
}
fn measure(doc: &ProjectDocument, placement: PlacementId, seeded: Option<&SelectedNoteIds>) {
    let cap = NoteSourceCount::new(1024);
    let mut quote = None;
    let counted = allocation_counter::measure(|| {
        quote = Some(doc.selected_source_storage_quote(placement, cap, seeded));
    });
    assert_eq!(counted.count_total, 0);
    let mut result = None;
    let built = allocation_counter::measure(|| {
        result = Some(prep(doc, placement, cap, seeded));
    });
    let result = result.unwrap();
    assert_eq!(result, oracle(doc, placement, cap, seeded));
    match result {
        Ok(source) => {
            let quote = quote.unwrap().unwrap();
            assert_eq!(built.bytes_total, quote.peak_backing_bytes().as_u64());
            assert_eq!(built.bytes_max, quote.peak_backing_bytes().as_u64());
            assert_eq!(
                u64::try_from(built.bytes_current).unwrap(),
                quote.retained_backing_bytes().as_u64()
            );
            assert_eq!(
                source.backing_bytes().unwrap(),
                quote.retained_backing_bytes()
            );
            for record in source.ornamented() {
                assert_eq!(
                    record.occurrence.path_capacity(),
                    record.occurrence.path().len()
                );
                assert!(record.occurrence.path().len() <= 1);
            }
        }
        Err(error) => {
            assert_eq!(built.bytes_current, 0);
            assert_eq!(built.count_current, 0);
            match quote.unwrap() {
                Ok(quote) => assert!(built.bytes_max <= quote.peak_backing_bytes().as_u64()),
                Err(count_error) => {
                    assert_eq!(error, count_error);
                    assert_eq!(built.count_total, 0);
                }
            }
        }
    }
}
#[test]
fn source_body_mode_matrix_matches_frozen_records_errors_and_allocation_bounds() {
    let (base, assets, placement) = setup();
    for curve in [
        OrnamentSpacing::Even,
        OrnamentSpacing::Accelerate,
        OrnamentSpacing::Decelerate,
    ] {
        for dynamics in [
            OrnamentDynamics::Flat,
            OrnamentDynamics::Crescendo,
            OrnamentDynamics::Decrescendo,
        ] {
            for position in [OrnamentPlacement::LeadIn, OrnamentPlacement::OnBeat] {
                for count in [0_u32, 1, 2, 64, 65] {
                    for spacing in [0, 1, 2, u64::MAX / u64::from(count.max(2) - 1)] {
                        for pitch in [0_u8, 60, 127] {
                            let mut data = base.clone();
                            for (index, note) in data.patterns[0].notes.iter_mut().enumerate() {
                                note.pitch = MidiNote::new(pitch).unwrap();
                                note.duration = match index {
                                    0 => None,
                                    1 => Some(TickSpan::new(0)),
                                    _ => Some(TickSpan::new(120)),
                                };
                                note.ornament = Some(Ornament {
                                    count: OrnamentHitCount::new(count),
                                    spacing: TickSpan::new(spacing),
                                    spacing_curve: curve,
                                    dynamics,
                                    placement: position,
                                    pitch_offset: PitchOffset::try_from(
                                        Semitones::new(if pitch == 0 {
                                            -7.0
                                        } else if pitch == 127 {
                                            7.0
                                        } else {
                                            0.0
                                        })
                                        .unwrap(),
                                    )
                                    .unwrap(),
                                    grace_gate: UnitValue::try_from(0.5).unwrap(),
                                });
                            }
                            let doc = data.validate(&assets).unwrap();
                            let empty = SelectedNoteIds::prepare(NoteSourceCount::new(0)).unwrap();
                            let selected = selected([doc.data().patterns[0].notes[0].id]);
                            for seeds in [None, Some(&empty), Some(&selected)] {
                                measure(&doc, placement, seeds);
                            }
                        }
                    }
                }
            }
        }
    }
}
#[test]
fn source_caps_ties_hidden_notes_and_selected_ceiling_refusals_keep_exact_behavior() {
    let (data, assets, placement) = setup();
    let doc = data.validate(&assets).unwrap();
    let expected = prep(&doc, placement, NoteSourceCount::new(6), None).unwrap();
    assert_eq!(&expected.ornamented()[..2], &expected.raw()[1..]);
    assert_eq!(expected.ornamented()[2], expected.raw()[0]);
    assert_eq!(
        doc.note_source_storage_quote(placement, NoteSourceCount::new(6))
            .unwrap(),
        doc.selected_source_storage_quote(placement, NoteSourceCount::new(6), None)
            .unwrap()
    );
    for (placed, transport) in [(0, 0), (2, 3), (u64::MAX, u64::MAX)] {
        assert_eq!(
            doc.prepare_note_sources(
                placement,
                PlacementPass::new(placed),
                TransportPass::new(transport),
                NoteSourceCount::new(6)
            ),
            original::prepare(
                &doc,
                placement,
                PlacementPass::new(placed),
                TransportPass::new(transport),
                NoteSourceCount::new(6),
                None
            )
        );
    }
    let mut empty = doc.candidate();
    empty.patterns[0].notes.clear();
    empty.patterns[0].note_order.clear();
    let empty = empty.validate(&assets).unwrap();
    measure(&empty, placement, None);
    let counted = allocation_counter::measure(|| {
        assert_eq!(
            prep(&doc, placement, NoteSourceCount::new(5), None),
            Err(NoteSourceError::Capacity {
                required: NoteSourceCount::new(6),
                capacity: NoteSourceCount::new(5)
            })
        );
    });
    assert_eq!(counted.count_total, 0);
    assert!(expected.raw()[0].onset().get() > 960);
    let mut reverse = doc.candidate();
    reverse.patterns[0].notes.reverse();
    let reversed = reverse.validate(&assets).unwrap();
    assert_eq!(
        prep(&reversed, placement, NoteSourceCount::new(6), None).unwrap(),
        expected
    );
    let empty = SelectedNoteIds::prepare(NoteSourceCount::new(0)).unwrap();
    let raw = prep(&doc, placement, NoteSourceCount::new(3), Some(&empty)).unwrap();
    assert_eq!(raw.raw(), expected.raw());
    assert!(raw.ornamented().is_empty());
    measure(&doc, placement, None);
    measure(&doc, placement, Some(&empty));
}
#[test]
fn stack_onsets_match_original_rational_arithmetic_and_reject_invalid_private_inputs() {
    for curve in [
        OrnamentSpacing::Even,
        OrnamentSpacing::Accelerate,
        OrnamentSpacing::Decelerate,
    ] {
        for count in 2_u32..=64 {
            for spacing in [1, 2, u64::MAX / u64::from(count - 1)] {
                let span = u64::from(count - 1) * spacing;
                let mut result = None;
                let counted = allocation_counter::measure(|| {
                    result = Some(ornament_onsets(curve, count, span).unwrap());
                });
                assert_eq!(counted.count_total, 0);
                assert_eq!(
                    result.unwrap().as_slice(),
                    original::onsets(curve, count, span).unwrap()
                );
            }
        }
    }
    for (count, span) in [(0, 0), (1, 0), (65, 64), (2, 0)] {
        assert!(ornament_onsets(OrnamentSpacing::Even, count, span).is_err());
    }
}

fn selected(ids: impl IntoIterator<Item = NoteId>) -> SelectedNoteIds {
    let ids: Vec<_> = ids.into_iter().collect();
    let mut out = SelectedNoteIds::prepare(NoteSourceCount::new(ids.len())).unwrap();
    for id in ids {
        out.insert(id).unwrap();
    }
    out
}
