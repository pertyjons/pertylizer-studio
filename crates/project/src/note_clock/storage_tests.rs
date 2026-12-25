//! Exact clock construction and bounded observations against the frozen originals.
use super::*;
use crate::{
    automation::SongTick,
    canonical_test_fixture as fixture,
    note_sources::NoteSourceCount,
    note_transforms::{NoteMaterialCount, NoteTransformLimits, NoteTransformWork},
    transport::TempoChange,
};
fn document(default: f64, changes: &[(u64, f64, TempoShape)]) -> ProjectDocument {
    let (mut data, assets) = fixture::fixture();
    data.transport.default_tempo = TempoBpm::try_from(default).unwrap();
    data.transport.tempo_changes = changes
        .iter()
        .map(|&(tick, bpm, shape)| TempoChange {
            at: SongTick::new(tick),
            bpm: TempoBpm::try_from(bpm).unwrap(),
            shape,
        })
        .collect();
    data.validate(&assets).unwrap()
}
fn point(tick: i128) -> ProjectClockPoint {
    ProjectClockPoint::at_tick(SignedSongTick::new(tick)).unwrap()
}
fn compare_queries(a: &PreparedProjectNoteClock, b: &PreparedProjectNoteClock) {
    for tick in [
        -(1_i128 << 52),
        -960,
        -1,
        0,
        1,
        2,
        120,
        480,
        960,
        1920,
        1_i128 << 52,
    ] {
        for offset in [
            ClockPointOffset::AtTick,
            ClockPointOffset::BeforeHalf,
            ClockPointOffset::AfterHalf,
        ] {
            let Ok(at) = ProjectClockPoint::build(SignedSongTick::new(tick), offset) else {
                continue;
            };
            assert_eq!(
                a.seconds_at(at).map(|s| s.as_f64().to_bits()),
                b.seconds_at(at).map(|s| s.as_f64().to_bits())
            );
            assert_eq!(
                a.tempo_at(at).map(|s| s.as_f64().to_bits()),
                b.tempo_at(at).map(|s| s.as_f64().to_bits())
            );
            for end in [point(-1), point(0), point(1920)] {
                assert_eq!(
                    a.interval_seconds(at, end).map(|s| s.as_f64().to_bits()),
                    b.interval_seconds(at, end).map(|s| s.as_f64().to_bits())
                );
            }
        }
    }
}
#[test]
fn prepared_clock_shapes_caps_segments_bits_and_exact_backings_match_original() {
    for ticks in [
        vec![],
        vec![0],
        vec![1],
        vec![0, 960],
        vec![1, 960],
        vec![0, 1, 2],
        vec![120, 240, 480],
    ] {
        for mask in 0..8 {
            for default in [3.34e-307, 120.0, 1e100] {
                let changes: Vec<_> = ticks
                    .iter()
                    .enumerate()
                    .map(|(i, &tick)| {
                        (
                            tick,
                            [60.0, 137.0, 240.0][i],
                            if mask & (1 << i) == 0 {
                                TempoShape::Step
                            } else {
                                TempoShape::LinearPeriod
                            },
                        )
                    })
                    .collect();
                let doc = document(default, &changes);
                let count = doc
                    .project_note_clock_storage_quote(NoteClockSegmentCount::new(usize::MAX))
                    .unwrap()
                    .segments()
                    .get();
                for capacity in 0..=count + 1 {
                    let capacity = NoteClockSegmentCount::new(capacity);
                    let mut quote = None;
                    let measure = allocation_counter::measure(|| {
                        quote = Some(doc.project_note_clock_storage_quote(capacity));
                    });
                    assert_eq!(measure.count_total, 0);
                    let old = original::prepare(&doc, capacity);
                    let mut actual = None;
                    let measure = allocation_counter::measure(|| {
                        actual = Some(doc.prepare_project_note_clock(capacity));
                    });
                    let actual = actual.unwrap();
                    assert_eq!(actual, old);
                    if let Ok(clock) = actual {
                        let quote = quote.unwrap().unwrap();
                        assert_eq!(measure.bytes_total, quote.peak_backing_bytes().as_u64());
                        assert_eq!(
                            u64::try_from(measure.bytes_current).unwrap(),
                            quote.retained_backing_bytes().as_u64()
                        );
                        assert_eq!(
                            clock.backing_bytes().unwrap(),
                            quote.retained_backing_bytes()
                        );
                        compare_queries(&clock, &old.unwrap());
                    } else {
                        assert_eq!(measure.bytes_current, 0);
                        if quote.unwrap().is_err() {
                            assert_eq!(measure.count_total, 0);
                        }
                    }
                }
            }
        }
    }
}
#[test]
fn coordinate_and_time_failures_keep_precedence_and_release_all_temporary_storage() {
    for changes in [
        vec![((1_u64 << 52) + 1, 90.0, TempoShape::Step)],
        vec![(1920, 90.0, TempoShape::Step)],
    ] {
        let doc = document(3.34e-307, &changes);
        for capacity in [0, 1, 2, 3] {
            let capacity = NoteClockSegmentCount::new(capacity);
            let old = original::prepare(&doc, capacity);
            let mut actual = None;
            let measured = allocation_counter::measure(|| {
                actual = Some(doc.prepare_project_note_clock(capacity));
            });
            assert_eq!(actual.as_ref().unwrap(), &old);
            assert!(actual.unwrap().is_err());
            assert_eq!(measured.bytes_current, 0);
            if capacity.get() < 2 {
                assert_eq!(measured.count_total, 0);
            }
        }
    }
}
fn permutations(values: &mut [usize], first: usize, visit: &mut impl FnMut(&[usize])) {
    if first == values.len() {
        visit(values);
        return;
    }
    for index in first..values.len() {
        values.swap(first, index);
        permutations(values, first + 1, visit);
        values.swap(first, index);
    }
}
#[test]
fn shuffled_observations_keep_duplicate_and_both_neighbor_refusals_without_growth() {
    let quote = NoteClockObservationStorageQuote::for_work(NoteTransformWork::new(2)).unwrap();
    permutations(&mut [0, 1, 2, 3, 4], 0, &mut |order| {
        let mut table = ClockSamples::prepare(quote).unwrap();
        let mut old = original::ClockSamples::default();
        for &index in order {
            let tick = i128::try_from(index).unwrap() - 2;
            let at = point(tick);
            let value = ProjectClockSeconds(f64::from(i32::try_from(tick).unwrap()));
            let expected = old.record(at, value);
            let duplicate = old.record(at, value);
            let other = ProjectClockSeconds(value.as_f64() + 0.25);
            let conflict = old.record(at, other);
            let measured = allocation_counter::measure(|| {
                assert_eq!(table.record(at, value).unwrap(), expected);
                assert_eq!(table.record(at, value).unwrap(), duplicate);
                assert_eq!(table.record(at, other).unwrap(), conflict);
                for lookup in -3..=3 {
                    assert_eq!(table.get(point(lookup)), old.get(point(lookup)));
                }
            });
            assert_eq!(measured.count_total, 0);
        }
        assert_eq!(table.backing_bytes().unwrap(), quote.backing_bytes());
    });
    let mut table = ClockSamples::prepare(quote).unwrap();
    let mut old = original::ClockSamples::default();
    for (tick, value) in [
        (0, 0.0),
        (4, 4.0),
        (2, 5.0),
        (2, 2.0),
        (3, 1.0),
        (1, 3.0),
        (2, 3.0),
        (2, 2.0),
    ] {
        assert_eq!(
            table
                .record(point(tick), ProjectClockSeconds(value))
                .unwrap(),
            old.record(point(tick), ProjectClockSeconds(value))
        );
        for tick in -1..=5 {
            assert_eq!(table.get(point(tick)), old.get(point(tick)));
        }
    }
}
#[test]
fn observation_quote_exact_grant_empty_and_full_capacity_are_explicit() {
    for work in [0, 1, 2, 4096, usize::MAX] {
        let mut quote = None;
        let measured = allocation_counter::measure(|| {
            quote = Some(NoteClockObservationStorageQuote::for_work(
                NoteTransformWork::new(work),
            ));
        });
        assert_eq!(measured.count_total, 0);
        if work == usize::MAX {
            assert_eq!(quote.unwrap(), Err(NoteClockError::StorageLayout));
            continue;
        }
        let quote = quote.unwrap().unwrap();
        assert_eq!(quote.observations().get(), 4 * work);
        let mut table = None;
        let measured = allocation_counter::measure(|| {
            table = Some(ClockSamples::prepare(quote).unwrap());
        });
        let mut table = table.unwrap();
        assert_eq!(measured.bytes_total, quote.backing_bytes().as_u64());
        if work > 2 {
            continue;
        }
        let count = quote.observations().get();
        let measured = allocation_counter::measure(|| {
            for index in 0..count {
                assert!(
                    table
                        .record(
                            point(i128::try_from(index).unwrap()),
                            ProjectClockSeconds(f64::from(u32::try_from(index).unwrap()))
                        )
                        .unwrap()
                );
            }
            assert_eq!(
                table.record(
                    point(i128::try_from(count).unwrap()),
                    ProjectClockSeconds(f64::from(u32::try_from(count).unwrap()))
                ),
                Err(NoteClockError::StorageCapacity("clock observations"))
            );
            if count > 0 {
                assert!(table.record(point(0), ProjectClockSeconds(0.0)).unwrap());
                assert!(!table.record(point(0), ProjectClockSeconds(1.0)).unwrap());
            }
        });
        assert_eq!(measured.count_total, 0);
        assert_eq!(table.0.len(), count);
    }
}
#[test]
fn placement_quote_guards_and_retained_clock_snapshot_are_allocation_free_and_exact() {
    use crate::{identity::PlacementId, occurrence::PlacementPass, timeline::Placement};
    let doc = document(120.0, &[]);
    let placement = doc.data().placements[0].id();
    for id in [placement, PlacementId::try_from(u64::MAX).unwrap()] {
        for pass in [0, 1, u64::MAX] {
            for cap in [0, 1, 2] {
                let pass = PlacementPass::new(pass);
                let cap = NoteClockSegmentCount::new(cap);
                let mut quote = None;
                let measured = allocation_counter::measure(|| {
                    quote = Some(doc.placement_note_clock_storage_quote(id, pass, cap));
                });
                assert_eq!(measured.count_total, 0);
                let clock = doc.prepare_placement_note_clock(id, pass, cap);
                match (quote.unwrap(), clock) {
                    (Ok(quote), Ok(clock)) => assert_eq!(
                        clock.project_clock().backing_bytes().unwrap(),
                        quote.retained_backing_bytes()
                    ),
                    (Err(a), Err(b)) => assert_eq!(a, b),
                    _ => panic!("quote/clock disposition differs"),
                }
            }
        }
    }
    let prepared = doc
        .prepare_project_note_clock(NoteClockSegmentCount::new(1))
        .unwrap();
    let mut data = doc.candidate();
    data.transport.default_tempo = TempoBpm::try_from(60.0).unwrap();
    let newer = data
        .validate(&crate::assets::CanonicalAssets::default())
        .unwrap();
    assert_eq!(prepared.seconds_at(point(960)).unwrap().as_f64(), 0.5);
    assert_eq!(
        newer
            .prepare_project_note_clock(NoteClockSegmentCount::new(1))
            .unwrap()
            .seconds_at(point(960))
            .unwrap()
            .as_f64(),
        1.0
    );
    let mut data = doc.candidate();
    let Placement::Pattern(placed) = &mut data.placements[0] else {
        panic!()
    };
    placed.start = SongTick::new((1_u64 << 52) + 1);
    let outside = data
        .validate(&crate::assets::CanonicalAssets::default())
        .unwrap();
    let mut result = None;
    let measured = allocation_counter::measure(|| {
        result = Some(outside.placement_note_clock_storage_quote(
            placement,
            PlacementPass::new(0),
            NoteClockSegmentCount::new(0),
        ));
    });
    assert_eq!(measured.count_total, 0);
    assert!(matches!(
        result.unwrap(),
        Err(crate::note_placement_clock::PlacementNoteClockError::Clock(
            NoteClockError::Position { .. }
        ))
    ));
}

fn arp_document(rate: serde_json::Value) -> (ProjectDocument, crate::identity::PlacementId) {
    use crate::{
        authoring::AllocationAuthority,
        note_grid::{NoteGrid, NoteGridNode, NoteGridOutput},
        notes::{ClipTick, TickSpan},
    };
    let (mut data, assets) = fixture::fixture();
    let authority = AllocationAuthority::open(data.allocation.clone());
    let mut batch = authority.begin();
    let graph = batch.allocate().unwrap();
    let node = batch.allocate().unwrap();
    let config=serde_json::from_value(serde_json::json!({"arpeggiator":{"mode":"up_down","rate":rate,"octaves":2,"gate":0.5,"swing":0.2,
        "velocity":"as_played","latch":true,"legato":false,"continuous_phase":false,"custom":[]}})).unwrap();
    data.note_graphs.push(NoteGrid {
        id: graph,
        name: String::new(),
        description: String::new(),
        color: None,
        nodes: vec![NoteGridNode {
            id: node,
            description: String::new(),
            config,
        }],
        edges: vec![],
        output: NoteGridOutput::Node(node),
    });
    data.patterns[0].note_graph = Some(graph);
    let template = data.patterns[0].notes[0].clone();
    data.patterns[0].notes.clear();
    for (index, (start, duration)) in [(0, 60), (16, 90), (32, 180)].into_iter().enumerate() {
        let mut note = template.clone();
        if index > 0 {
            note.id = batch.allocate().unwrap();
        }
        note.start = ClipTick::new(start);
        note.duration = Some(TickSpan::new(duration));
        data.patterns[0].notes.push(note);
    }
    data.patterns[0].note_order = data.patterns[0].notes.iter().map(|n| n.id).collect();
    data.allocation = batch.candidate_snapshot(&authority).unwrap();
    let placement = data.placements[0].id();
    (data.validate(&assets).unwrap(), placement)
}
#[test]
fn real_physical_queries_fit_four_work_without_integer_observation_allocation() {
    use crate::{
        note_generation::GeneratorWindow,
        occurrence::{LocalNoteTick, PlacementPass, TransportPass},
    };
    let mut saw_physical = false;
    let mut saw_success = false;
    for physical in [false, true] {
        let (doc, placement) = arp_document(if physical {
            serde_json::json!({"milli_hertz":5000})
        } else {
            serde_json::json!({"ticks":30})
        });
        for work in [0, 64, 4096, 32_768] {
            let cap = NoteTransformLimits {
                graph: crate::note_grid::NoteGridAnalysisLimits {
                    nodes: 1.try_into().unwrap(),
                    edges: 1.try_into().unwrap(),
                },
                sources: NoteSourceCount::new(64),
                material: NoteMaterialCount::new(128),
                work: NoteTransformWork::new(work),
            };
            storage::begin_trace();
            let result = doc.prepare_scripted_note_transforms(
                placement,
                PlacementPass::new(0),
                TransportPass::new(0),
                GeneratorWindow::new(LocalNoteTick::new(-4), LocalNoteTick::new(400)).unwrap(),
                cap,
                NoteClockSegmentCount::new(8),
            );
            let trace = storage::end_trace();
            assert!(trace.lookups <= 4 * work);
            assert!(trace.insertions <= trace.lookups);
            assert!(trace.max_len <= trace.max_capacity);
            if physical {
                if trace.tables > 0 {
                    assert_eq!(trace.max_capacity, 4 * work);
                }
                saw_physical |= trace.lookups > 0;
                if let Ok(result) = result {
                    assert!(trace.lookups <= 4 * result.work().get());
                    saw_success = true;
                }
            } else {
                assert_eq!(trace.lookups, 0);
                assert_eq!(trace.max_capacity, 0);
            }
        }
    }
    assert!(saw_physical && saw_success);
}
#[test]
fn observation_layout_refusal_reaches_the_existing_arpeggiator_clock_wrapper() {
    use crate::{
        note_arpeggiator::ArpeggiatorError,
        note_generation::GeneratorWindow,
        note_placement_clock::PlacementNoteClockError,
        note_transforms::ScriptedNoteTransformError,
        occurrence::{LocalNoteTick, PlacementPass, TransportPass},
    };
    let (doc, placement) = arp_document(serde_json::json!({"milli_hertz":5000}));
    let cap = NoteTransformLimits {
        graph: crate::note_grid::NoteGridAnalysisLimits {
            nodes: 1.try_into().unwrap(),
            edges: 1.try_into().unwrap(),
        },
        sources: NoteSourceCount::new(64),
        material: NoteMaterialCount::new(128),
        work: NoteTransformWork::new(usize::MAX),
    };
    let result = doc.prepare_scripted_note_transforms(
        placement,
        PlacementPass::new(0),
        TransportPass::new(0),
        GeneratorWindow::new(LocalNoteTick::new(0), LocalNoteTick::new(1)).unwrap(),
        cap,
        NoteClockSegmentCount::new(8),
    );
    assert!(matches!(
        result,
        Err(ScriptedNoteTransformError::Arpeggiator {
            cause: ArpeggiatorError::Clock(PlacementNoteClockError::Clock(
                NoteClockError::StorageLayout
            )),
            ..
        })
    ));
}
