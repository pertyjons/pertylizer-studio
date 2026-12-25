use super::*;
use crate::authoring::revision::{OpenInstanceCount, OpenInstanceRegistry};
mod canonical_fixture {
    pub use crate::canonical_test_fixture::fixture;
}
#[path = "../../tests/support/native_configurations.rs"]
mod native_configurations;
use crate::sample_test_fixture as sample_fixture;

#[test]
fn snapshot_storage_matches_actual_retained_allocations_and_quote_allocates_nothing() {
    for fixture in [canonical_fixture::fixture, sample_fixture::fixture] {
        // Construct every input inside the measurement and leave only one pin alive.
        // Dropping the owner also releases its admitted history and script floors.
        let mut snapshot = None;
        let actual = allocation_counter::measure(|| {
            let (mut candidate, assets) = fixture();
            candidate.metadata.name.reserve(700);
            candidate.patterns.reserve(19);
            candidate.patterns[0].notes.reserve(41);
            candidate.patterns[0].name.reserve(73);
            let owner = OpenInstanceRegistry::new(OpenInstanceCount::new(1))
                .open_with(candidate, assets, |bytes| {
                    bytes.fill(37);
                    Ok(())
                })
                .unwrap();
            snapshot = Some(owner.snapshot());
        });
        let snapshot = snapshot.unwrap();
        assert!(actual.bytes_current > 0);
        let mut quote = None;
        let measured = allocation_counter::measure(|| {
            quote = Some(snapshot.retained_storage_bytes().unwrap());
        });
        assert_eq!(measured.count_total, 0);
        assert_eq!(
            quote.unwrap().as_u64(),
            u64::try_from(actual.bytes_current).unwrap()
                + u64::try_from(size_of_val(&snapshot)).unwrap()
        );
        let cloned = snapshot.clone();
        assert_eq!(
            snapshot.retained_storage_bytes(),
            cloned.retained_storage_bytes()
        );
        drop(snapshot);
        assert_eq!(cloned.retained_storage_bytes().unwrap(), quote.unwrap());
    }
}

fn measured_decode<T: serde::de::DeserializeOwned + HeapBacking>(text: &str) {
    let mut owned = None;
    let actual = allocation_counter::measure(|| {
        owned = Some(serde_json::from_str::<T>(text).unwrap());
    });
    let owned = owned.unwrap();
    let mut quote = None;
    let price = allocation_counter::measure(|| {
        quote = Some(owned.heap_backing().unwrap());
    });
    assert_eq!(price.count_total, 0);
    assert_eq!(
        quote.unwrap().as_u64(),
        u64::try_from(actual.bytes_current).unwrap(),
        "{text}"
    );
}

#[test]
fn real_authored_native_shapes_match_measured_backing() {
    for (kind, body) in native_configurations::cases() {
        let text = serde_json::json!({kind:body}).to_string();
        measured_decode::<crate::graph::NodeDefinition>(&text);
    }
    for text in [
        r#"{"script":{"version":2,"domain":"control","source":"param knob = 0.25\nout = knob","state":"1","parameter_state":{"history":{"next":"1","entries":[{"name":"knob","id":"0"}]},"values":[{"id":"0","value":0.375}]},"bindings":{"rows":[]}}}"#.to_owned(),
        serde_json::json!({"mod_matrix":{"grid_size":"Grid1x1","slots":(0..16).map(|position|serde_json::json!({
            "position":position,"source":null,"destination":null,"amount":-0.25,"enabled":false,"script":null
        })).collect::<Vec<_>>()}}).to_string(),
    ] { measured_decode::<crate::graph::NodeDefinition>(&text); }
    for text in [
        r#"{"script":{"source":"out = note"}}"#,
        r#"{"step_lfo":{"steps":[0.25,0.75,1.0],"step_length":240}}"#,
        r#"{"chord":{"intervals":[0,4,7],"selection":"all","strum":10,"direction":"up"}}"#,
    ] {
        measured_decode::<crate::note_grid::NoteGridConfig>(text);
    }
    for text in [
        r#"{"macro":{"name":"retained macro name","value":0.375}}"#,
        r#"{"module":{"definition":{"amplifier":{"level":0.5,"pan":-0.25,"cv_bipolar":true}},"seed":null}}"#,
    ] {
        measured_decode::<crate::mod_grid::ModGridConfig>(text);
    }
    measured_decode::<crate::sampling::SampleOrigin>(
        r#"{"kind":"imported","path_hint":"an/inert/source/hint.wav"}"#,
    );
}

#[test]
fn nested_capacities_and_shared_owners_are_charged_without_sharing_credit() {
    let mut values = Vec::with_capacity(11);
    let mut text = String::with_capacity(127);
    text.push_str("kept");
    let capacity = text.capacity();
    values.push(Some(Box::new(text)));
    let expected = bytes::<Option<Box<String>>>(values.capacity())
        .unwrap()
        .add(bytes::<String>(1).unwrap())
        .unwrap()
        .add(bytes::<u8>(capacity).unwrap())
        .unwrap();
    assert_eq!(values.heap_backing().unwrap(), expected);
    let shared = Arc::new(values);
    let pins = [Arc::clone(&shared), shared];
    let one = pins[0].heap_backing().unwrap();
    assert_eq!(pins.heap_backing().unwrap(), one.add(one).unwrap());
    assert_eq!(
        Vec::<String>::new().heap_backing().unwrap(),
        SnapshotStorageBytes::NONE
    );
    assert_eq!(
        None::<String>.heap_backing().unwrap(),
        SnapshotStorageBytes::NONE
    );
}

#[test]
fn impossible_layouts_and_sum_overflow_refuse_instead_of_wrapping() {
    assert_eq!(bytes::<u64>(usize::MAX), Err(SnapshotStorageError));
    assert_eq!(
        SnapshotStorageBytes(u64::MAX).add(SnapshotStorageBytes(1)),
        Err(SnapshotStorageError)
    );
}

#[test]
fn supported_arc_unit_layout_matches_the_isolated_request() {
    let mut pin = None;
    let actual = allocation_counter::measure(|| {
        pin = Some(Arc::new(()));
    });
    assert_eq!(actual.count_total, 1);
    assert_eq!(
        u64::try_from(actual.bytes_current).unwrap(),
        arc_body::<()>().unwrap().as_u64()
    );
    drop(pin);
}
