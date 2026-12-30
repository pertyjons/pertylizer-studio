//! Authored notes and their ornaments.
use super::*;
use crate::canonical_test_fixture as fixture;
use crate::{authoring::AllocationAuthority, notes::ClipTick, values::PitchOffset};
use perty_core::units::Semitones;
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
    seeded: Option<&BTreeSet<NoteId>>,
) -> Result<PreparedNoteSources, NoteSourceError> {
    doc.prepare_selected_sources(
        placement,
        PlacementPass::new(2),
        TransportPass::new(3),
        capacity,
        seeded,
    )
}
#[test]
fn every_ornament_shape_expands_to_its_hits_in_onset_order_or_is_refused() {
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
                            let empty = BTreeSet::new();
                            let selected = BTreeSet::from([doc.data().patterns[0].notes[0].id]);
                            for seeds in [None, Some(&empty), Some(&selected)] {
                                let sources =
                                    prep(&doc, placement, NoteSourceCount::new(1024), seeds);
                                let expands = seeds.is_none_or(|ids| !ids.is_empty());
                                assert!(sources.is_ok() || (expands && count > 1));
                                if expands && count == 65 {
                                    assert!(matches!(
                                        sources,
                                        Err(NoteSourceError::OrnamentCapacity { .. })
                                    ));
                                } else if let Ok(sources) = sources {
                                    let hosts = seeds.map_or(3, BTreeSet::len);
                                    let hits = usize::try_from(count.max(1)).unwrap();
                                    assert_eq!(sources.ornamented().len(), hosts * hits);
                                    assert!(sources.ornamented().is_sorted_by_key(|n| n.onset()));
                                }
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
    let mut empty = doc.candidate();
    empty.patterns[0].notes.clear();
    empty.patterns[0].note_order.clear();
    let empty = empty.validate(&assets).unwrap();
    let nothing = prep(&empty, placement, NoteSourceCount::new(0), None).unwrap();
    assert!(nothing.raw().is_empty() && nothing.ornamented().is_empty());
    assert_eq!(
        prep(&doc, placement, NoteSourceCount::new(5), None),
        Err(NoteSourceError::Capacity {
            required: NoteSourceCount::new(6),
            capacity: NoteSourceCount::new(5)
        })
    );
    assert!(expected.raw()[0].onset().get() > 960);
    let mut reverse = doc.candidate();
    reverse.patterns[0].notes.reverse();
    let reversed = reverse.validate(&assets).unwrap();
    assert_eq!(
        prep(&reversed, placement, NoteSourceCount::new(6), None).unwrap(),
        expected
    );
    let empty = BTreeSet::new();
    let raw = prep(&doc, placement, NoteSourceCount::new(3), Some(&empty)).unwrap();
    assert_eq!(raw.raw(), expected.raw());
    assert!(raw.ornamented().is_empty());
}
#[test]
fn onsets_rise_strictly_from_zero_to_the_whole_span() {
    for curve in [
        OrnamentSpacing::Even,
        OrnamentSpacing::Accelerate,
        OrnamentSpacing::Decelerate,
    ] {
        for count in 2_u32..=64 {
            for spacing in [1, 2, u64::MAX / u64::from(count - 1)] {
                let span = u64::from(count - 1) * spacing;
                let onsets = ornament_onsets(curve, count, span).unwrap();
                let onsets = onsets.as_slice();
                assert_eq!((onsets[0], onsets[onsets.len() - 1]), (0, span));
                assert!(onsets.windows(2).all(|pair| pair[0] < pair[1]));
            }
        }
    }
    for (count, span) in [(0, 0), (1, 0), (65, 64), (2, 0)] {
        assert!(ornament_onsets(OrnamentSpacing::Even, count, span).is_err());
    }
}
