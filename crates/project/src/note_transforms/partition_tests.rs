//! Partition ownership against the frozen 71504df5 loop.
use super::*;
use crate::{
    authoring::AllocationAuthority,
    canonical_test_fixture as fixture,
    notes::{
        ClipTick, Ornament, OrnamentDynamics, OrnamentHitCount, OrnamentPlacement, OrnamentSpacing,
    },
    values::PitchOffset,
};
use perty_core::Semitones;
fn limits() -> NoteTransformLimits {
    NoteTransformLimits {
        graph: NoteGridAnalysisLimits {
            nodes: 32.try_into().unwrap(),
            edges: 64.try_into().unwrap(),
        },
        sources: NoteSourceCount::new(1000),
        material: NoteMaterialCount::new(1000),
        work: NoteTransformWork::new(1_000_000),
    }
}
fn ledger(limits: NoteTransformLimits) -> Ledger<'static> {
    Ledger {
        stream_domain: None,
        stream_rejections: Vec::new(),
        limits,
        work: NoteTransformWork::new(0),
        random: None,
        probability_rejections: NoteMaterialCount::new(0),
        script_rejections: NoteMaterialCount::new(0),
        generation: None,
        arpeggiation: None,
    }
}
fn sources(count: u32, lead: bool, reverse: bool, selected: bool) -> PreparedNoteSources {
    let (mut data, assets) = fixture::fixture();
    let authority = AllocationAuthority::open(data.allocation.clone());
    let mut batch = authority.begin();
    let mut template = data.patterns[0].notes[0].clone();
    template.legato = true;
    template.glide = Some(
        serde_json::from_str(r#"{"from":{"pitch":60},"time":30.0,"interpolation":"continuous"}"#)
            .unwrap(),
    );
    template.expression = Some(serde_json::from_str(
        r#"{"vibrato":{"depth":0.2,"rate":4.0,"delay":0.0,"shape":"sine"},"accent":1.1,"gate":0.7,"ghost":true,"probability":0.5}"#).unwrap());
    template.ornament = Some(Ornament {
        count: OrnamentHitCount::new(count),
        spacing: TickSpan::new(1),
        spacing_curve: OrnamentSpacing::Even,
        dynamics: OrnamentDynamics::Crescendo,
        placement: if lead {
            OrnamentPlacement::LeadIn
        } else {
            OrnamentPlacement::OnBeat
        },
        pitch_offset: PitchOffset::try_from(Semitones::ZERO).unwrap(),
        grace_gate: UnitValue::try_from(0.5).unwrap(),
    });
    data.patterns[0].notes.clear();
    for index in 0..4 {
        let mut note = template.clone();
        if index != 0 {
            note.id = batch.allocate().unwrap();
        }
        note.start = ClipTick::new(if index % 2 == 0 { 120 } else { 121 });
        note.duration = if index == 0 {
            None
        } else {
            Some(TickSpan::new(120))
        };
        data.patterns[0].notes.push(note);
    }
    data.patterns[0].note_order = data.patterns[0].notes.iter().map(|note| note.id).collect();
    if reverse {
        data.patterns[0].note_order.reverse();
    }
    data.allocation = batch.candidate_snapshot(&authority).unwrap();
    let placement = data.placements[0].id();
    let doc = data.validate(&assets).unwrap();
    let mut seeds = SelectedNoteIds::prepare(NoteSourceCount::new(1)).unwrap();
    seeds.insert(doc.data().patterns[0].notes[0].id).unwrap();
    doc.prepare_selected_sources(
        placement,
        PlacementPass::new(3),
        TransportPass::new(7),
        limits().sources,
        selected.then_some(&seeds),
    )
    .unwrap()
}
#[test]
fn partition_records_ties_paths_and_transfer_totals_match_frozen_loop() {
    for count in [0, 1, 2, 64] {
        for lead in [false, true] {
            for reverse in [false, true] {
                for selected in [false, true] {
                    let sources = sources(count, lead, reverse, selected);
                    let mut quote = None;
                    let measured = allocation_counter::measure(|| {
                        quote = Some(sources.partition_storage_quote(limits().material).unwrap());
                    });
                    assert_eq!(measured.count_total, 0);
                    let mut old_ledger = ledger(limits());
                    let mut old = partition_original::prepare(&sources, &mut old_ledger).unwrap();
                    let mut new_ledger = ledger(limits());
                    let mut partition = None;
                    let construction = allocation_counter::measure(|| {
                        partition =
                            Some(SourcePartition::prepare(&sources, &mut new_ledger).unwrap());
                    });
                    let mut partition = partition.unwrap();
                    assert_eq!(new_ledger.work, old_ledger.work);
                    assert_eq!(
                        construction.bytes_total,
                        partition.backing_bytes().unwrap().as_u64()
                    );
                    assert_eq!(
                        u64::try_from(construction.bytes_current).unwrap(),
                        construction.bytes_total
                    );
                    let mut transferred = 0;
                    for source in sources.raw().iter().rev() {
                        let NoteOrigin::Authored(id) = source.occurrence().origin() else {
                            panic!()
                        };
                        let expected = old.remove(&id);
                        let before = partition.backing_bytes().unwrap().as_u64();
                        let mut actual = None;
                        let measured = allocation_counter::measure(|| {
                            actual = partition.take(id).unwrap();
                        });
                        assert_eq!(actual, expected);
                        if let Some(notes) = &actual {
                            assert_eq!(notes.capacity(), notes.len());
                            let slots =
                                u64::try_from(notes.len() * size_of::<NoteSourceRecord>()).unwrap();
                            // Transfer allocates just the array; paths move unchanged.
                            assert_eq!(measured.bytes_total, slots);
                            transferred += slots;
                            let paths: u64 = notes
                                .iter()
                                .map(|note| {
                                    u64::try_from(
                                        note.occurrence().path_capacity()
                                            * size_of::<EmissionStep>(),
                                    )
                                    .unwrap()
                                })
                                .sum();
                            assert_eq!(partition.backing_bytes().unwrap().as_u64() + paths, before);
                        } else {
                            assert_eq!(measured.bytes_total, 0);
                        }
                        let measured = allocation_counter::measure(|| {
                            assert_eq!(partition.take(id).unwrap(), None);
                        });
                        assert_eq!(measured.count_total, 0);
                    }
                    assert!(old.is_empty());
                    assert_eq!(
                        construction.bytes_total + transferred,
                        quote.unwrap().as_u64()
                    );
                    assert_eq!(
                        partition.take(NoteId::try_from(u64::MAX).unwrap()).unwrap(),
                        None
                    );
                }
            }
        }
    }
}
#[test]
fn partition_material_and_work_refusals_keep_old_charges_and_release_partial_copies() {
    let sources = sources(2, true, true, false);
    let count = sources.ornamented().len();
    for material in [0, count - 1, count, count + 1] {
        for work in 0..=count + 1 {
            let mut cap = limits();
            cap.material = NoteMaterialCount::new(material);
            cap.work = NoteTransformWork::new(work);
            let mut old_ledger = ledger(cap);
            let old = old_ledger
                .material(count, None)
                .and_then(|()| partition_original::prepare(&sources, &mut old_ledger));
            let mut new_ledger = ledger(cap);
            let mut actual = None;
            let measured = allocation_counter::measure(|| {
                actual = Some(SourcePartition::prepare(&sources, &mut new_ledger));
            });
            let actual = actual.unwrap();
            assert_eq!(actual.as_ref().err(), old.as_ref().err());
            assert_eq!(new_ledger.work, old_ledger.work);
            if actual.is_err() {
                assert_eq!(measured.bytes_current, 0);
            }
            if material < count {
                assert_eq!(measured.count_total, 0);
            }
        }
    }
}
#[test]
fn fallible_record_copy_preserves_inline_payloads_and_exact_nonempty_paths() {
    let sources = sources(2, false, false, false);
    for source in sources.ornamented() {
        let mut copied = None;
        let measured = allocation_counter::measure(|| {
            copied = Some(source.try_copy().unwrap());
        });
        let copied = copied.unwrap();
        assert_eq!(&copied, source);
        assert_eq!(
            copied.occurrence().path_capacity(),
            source.occurrence().path().len()
        );
        assert_eq!(
            measured.bytes_total,
            u64::try_from(std::mem::size_of_val(source.occurrence().path())).unwrap()
        );
    }
}
#[test]
fn empty_selected_partition_is_allocation_free_and_has_no_host_entries() {
    let (data, assets) = fixture::fixture();
    let placement = data.placements[0].id();
    let doc = data.validate(&assets).unwrap();
    let empty = SelectedNoteIds::prepare(NoteSourceCount::new(0)).unwrap();
    let sources = doc
        .prepare_selected_sources(
            placement,
            PlacementPass::new(0),
            TransportPass::new(0),
            limits().sources,
            Some(&empty),
        )
        .unwrap();
    let mut state = ledger(limits());
    let measured = allocation_counter::measure(|| {
        assert_eq!(
            sources
                .partition_storage_quote(limits().material)
                .unwrap()
                .as_u64(),
            0
        );
        let mut partition = SourcePartition::prepare(&sources, &mut state).unwrap();
        assert_eq!(
            partition.take(doc.data().patterns[0].notes[0].id).unwrap(),
            None
        );
    });
    assert_eq!(measured.count_total, 0);
    assert_eq!(state.work.get(), 0);
}
