use super::*;
use crate::{
    assets::CanonicalAssets,
    authoring::revision::{OpenInstanceCount, OpenInstanceRegistry},
    automation::SongTick,
    note_clock::NoteClockSegmentCount,
    note_intervals::{NoteIntervalError, storage as tail},
    occurrence::{PlacementPass, TransportPass},
};
fn capture(document: &ProjectDocument) -> ProjectSnapshot {
    OpenInstanceRegistry::new(OpenInstanceCount::new(1))
        .open_with(
            document.data().clone(),
            CanonicalAssets::default(),
            |bytes| {
                bytes.fill(77);
                Ok(())
            },
        )
        .unwrap()
        .snapshot()
}
fn request(placement: PlacementId) -> PlacementSourceRequest {
    PlacementSourceRequest::new(
        placement,
        PlacementPass::new(0),
        TransportPass::new(3),
        SongTick::new(20_000),
    )
}
fn limits() -> NoteTransformLimits {
    super::super::material_tests::limits()
}
#[test]
fn complete_pipeline_bound_dominates_real_preparation_and_matches_parent() {
    let cases = [
        vec![],
        vec![r#"{"chord":{"intervals":[0,4,7],"selection":"all","strum":2,"direction":"up"}}"#],
        vec![r#"{"probability_gate":{"probability":1.0,"seed":"7"}}"#],
        vec![
            r#"{"euclidean":{"steps":4,"pulses":3,"rotation":1,"step_length":60,"pitch":60,"velocity":0.75}}"#,
        ],
        vec![r#"{"script":{"source":"out.pitch = note_pitch + 1\nout.vel = note_vel * 0.5"}}"#],
        vec![r#"{"script":{"source":"arr a = [0,1]\nout.pitch = a[99]\nout.vel = note_vel"}}"#],
        vec![
            r#"{"arpeggiator":{"mode":"up_down","rate":{"milli_hertz":5000},"octaves":2,"gate":0.5,"swing":0.2,"velocity":"ramp_up","latch":true,"legato":true,"continuous_phase":true,"custom":[]}}"#,
        ],
    ];
    for configs in cases {
        let configs = configs.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        for shared in [false, true] {
            let (document, placement) = super::super::material_tests::setup(&configs, shared);
            let snapshot = capture(&document);
            let request = request(placement);
            let mut quote = None;
            let pricing = allocation_counter::measure(|| {
                quote = Some(
                    PlacementSourceStorageQuote::for_request(
                        &snapshot,
                        request,
                        limits(),
                        NoteClockSegmentCount::new(64),
                    )
                    .unwrap(),
                );
            });
            assert_eq!(pricing.count_total, 0);
            let quote = quote.unwrap();
            assert_eq!(
                quote.capture_pinning_bound().as_u64(),
                snapshot.retained_storage_bytes().unwrap().as_u64()
            );
            let mut result = None;
            let actual = allocation_counter::measure(|| {
                result = Some(
                    snapshot
                        .prepare_placement_source(request, limits(), NoteClockSegmentCount::new(64))
                        .unwrap(),
                );
            });
            let result = result.unwrap();
            assert!(!result.intervals().dispositions().is_empty(), "{configs:?}");
            if configs.iter().any(|s| s.contains("a[99]")) {
                assert!(!result.intervals().diagnostics().is_empty());
            }
            let parent = snapshot
                .prepare_placement_source_parent(request, limits(), NoteClockSegmentCount::new(64))
                .unwrap();
            assert_eq!(result.intervals(), parent.intervals());
            assert_eq!(result.revision(), parent.revision());
            assert_eq!(result.request(), parent.request());
            let pin = quote.capture_pinning_bound().as_u64();
            assert!(
                quote.construction_backing_bound().as_u64() >= actual.bytes_max + pin,
                "{configs:?}"
            );
            assert!(
                quote.retained_backing_bound().as_u64()
                    >= u64::try_from(actual.bytes_current).unwrap() + pin,
                "{configs:?}"
            );
        }
    }
}
#[test]
fn quote_defers_ordinary_errors_and_unused_clock_capacity() {
    let (document, placement) = super::super::material_tests::setup(&[], false);
    for seed in [document.data().seed, None] {
        let mut data = document.data().clone();
        data.seed = seed;
        let snapshot = capture(&data.validate(&CanonicalAssets::default()).unwrap());
        for requested in [
            request(placement),
            request(PlacementId::try_from(u64::MAX).unwrap()),
            PlacementSourceRequest::new(
                placement,
                PlacementPass::new(0),
                TransportPass::new(3),
                SongTick::new(0),
            ),
        ] {
            for (sources, work) in [(1024, 20_000), (0, 20_000), (1024, 0)] {
                let mut capacity = limits();
                capacity.sources = NoteSourceCount::new(sources);
                capacity.work = NoteTransformWork::new(work);
                assert!(
                    PlacementSourceStorageQuote::for_request(
                        &snapshot,
                        requested,
                        capacity,
                        NoteClockSegmentCount::new(0)
                    )
                    .is_ok()
                );
                let current = snapshot.prepare_placement_source(
                    requested,
                    capacity,
                    NoteClockSegmentCount::new(0),
                );
                let parent = snapshot.prepare_placement_source_parent(
                    requested,
                    capacity,
                    NoteClockSegmentCount::new(0),
                );
                assert_eq!(format!("{current:?}"), format!("{parent:?}"));
            }
        }
    }
}

#[test]
fn empty_sources_and_compiler_failure_are_bounded_and_preserve_parent_result() {
    for invalid_script in [false, true] {
        let configs = if invalid_script {
            vec![r#"{"script":{"source":"out.pitch = ("}}"#.to_owned()]
        } else {
            vec![]
        };
        let (document, placement) = super::super::material_tests::setup(&configs, false);
        let mut data = document.data().clone();
        let mut capacity = limits();
        if !invalid_script {
            data.patterns[0].notes.clear();
            data.patterns[0].note_order.clear();
            capacity.sources = NoteSourceCount::new(0);
            capacity.material = NoteMaterialCount::new(0);
        }
        let snapshot = capture(&data.validate(&CanonicalAssets::default()).unwrap());
        let requested = request(placement);
        let quote = PlacementSourceStorageQuote::for_request(
            &snapshot,
            requested,
            capacity,
            NoteClockSegmentCount::new(0),
        )
        .unwrap();
        let mut result = None;
        let actual = allocation_counter::measure(|| {
            result = Some(snapshot.prepare_placement_source(
                requested,
                capacity,
                NoteClockSegmentCount::new(0),
            ));
        });
        let result = result.unwrap();
        let parent = snapshot.prepare_placement_source_parent(
            requested,
            capacity,
            NoteClockSegmentCount::new(0),
        );
        assert_eq!(format!("{result:?}"), format!("{parent:?}"));
        assert_eq!(result.is_err(), invalid_script);
        assert!(
            quote.construction_backing_bound().as_u64()
                >= actual.bytes_max + quote.capture_pinning_bound().as_u64()
        );
        assert!(
            quote.retained_backing_bound().as_u64()
                >= u64::try_from(actual.bytes_current).unwrap()
                    + quote.capture_pinning_bound().as_u64()
        );
    }
}
#[test]
fn checked_tail_owners_preserve_first_duplicate_and_error_identity() {
    let (document, placement) = super::super::material_tests::setup(&[], false);
    let snapshot = capture(&document);
    let source = snapshot
        .prepare_placement_source(request(placement), limits(), NoteClockSegmentCount::new(64))
        .unwrap();
    let notes = source.intervals().dispositions();
    let first = notes[2].shaped_intent().clone();
    let other = notes[0].shaped_intent().clone();
    let repeated = [first.clone(), other.clone(), first, other];
    let error = tail::check_occurrences(&repeated).unwrap_err();
    let NoteIntervalError::DuplicateOccurrence { occurrence } = error else {
        panic!("wrong error");
    };
    assert_eq!(occurrence.occurrence(), repeated[0].occurrence());
    let mut captured = None;
    let actual = allocation_counter::measure(|| {
        captured = Some(tail::copy_error(repeated[0].occurrence()).unwrap());
    });
    assert_eq!(
        captured.unwrap().occurrence(),
        &repeated[0].occurrence().clone()
    );
    assert_eq!(
        u64::try_from(actual.bytes_current).unwrap(),
        bytes::<LogicalNoteOccurrence>(1).unwrap()
            + bytes::<EmissionStep>(repeated[0].occurrence().path().len()).unwrap()
    );
    assert_eq!(
        actual.count_total,
        1 + u64::from(!repeated[0].occurrence().path().is_empty())
    );
    let count = NoteMaterialCount::new(2);
    assert!(matches!(
        tail::reserve_with::<u64>(count, "short", |_, _| Ok(())),
        Err(tail::NoteIntervalStorageError::Capacity("short"))
    ));
    assert!(matches!(
        tail::reserve_with::<u64>(count, "large", |out, n| out.try_reserve_exact(n + 1)),
        Err(tail::NoteIntervalStorageError::Capacity("large"))
    ));
    assert!(matches!(
        tail::reserve_with::<u64>(count, "nonempty", |out, n| {
            out.try_reserve_exact(n)?;
            out.push(1);
            Ok(())
        }),
        Err(tail::NoteIntervalStorageError::Capacity("nonempty"))
    ));
    let mut empty = Vec::new();
    assert!(tail::push(&mut empty, 1_u64, "full").is_err());
    let mut failed = None;
    let cleanup = allocation_counter::measure(|| {
        failed = Some(tail::copy_error_with(repeated[0].occurrence(), |_, _| {
            Vec::<u8>::new().try_reserve_exact(usize::MAX)
        }));
    });
    assert!(matches!(
        failed.unwrap(),
        Err(tail::NoteIntervalStorageError::Allocation(
            "occurrence diagnostic"
        ))
    ));
    assert_eq!(cleanup.bytes_current, 0);
}
#[test]
fn impossible_pipeline_layout_refuses_without_allocating() {
    let (document, placement) = super::super::material_tests::setup(&[], false);
    let snapshot = capture(&document);
    let mut capacity = limits();
    capacity.material = NoteMaterialCount::new(usize::MAX);
    let mut result = None;
    let measured = allocation_counter::measure(|| {
        result = Some(PlacementSourceStorageQuote::for_request(
            &snapshot,
            request(placement),
            capacity,
            NoteClockSegmentCount::new(64),
        ));
    });
    assert!(result.unwrap().is_err());
    assert_eq!(measured.count_total, 0);
}
