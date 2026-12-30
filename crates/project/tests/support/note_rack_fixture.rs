//! A small canonical root for the authoring operation, without engine/UI state.
use perty_core::{
    midi::MidiNote,
    units::{Cents, Hertz},
};
use perty_project::{
    assets::CanonicalAssets,
    authoring::{AllocationAuthority, AllocationBatch},
    document::ProjectCandidate,
    identity::*,
    tuning::*,
};
use serde_json::json;
fn mint<I: PersistentId>(batch: &mut AllocationBatch) -> I {
    batch.allocate().unwrap()
}

pub fn fixture() -> (ProjectCandidate, CanonicalAssets) {
    let authority =
        AllocationAuthority::open(AllocationState::new(ProjectNamespace::from_bytes([23; 16])));
    let mut batch = authority.begin();
    let tuning: TuningId = mint(&mut batch);
    let keyboard = KeyboardMapping::new(
        mint(&mut batch),
        std::array::from_fn(|key| ScaleDegree::new(i32::try_from(key).unwrap() - 69)),
    );
    let scale = ScaleDefinition::new(
        ScaleInterval::Ratio {
            numerator: 2.try_into().unwrap(),
            denominator: 1.try_into().unwrap(),
        },
        vec![ScaleInterval::Cents {
            value: ScaleCents::try_from(Cents::ZERO).unwrap(),
        }],
    )
    .unwrap();
    let tuning = TuningDefinition::new(
        tuning,
        "Reference".into(),
        scale,
        keyboard,
        MidiNote::A4,
        ReferenceFrequency::try_from(Hertz::A4).unwrap(),
        None,
    )
    .unwrap();
    let master: BusId = mint(&mut batch);
    let master_graph: GraphId = mint(&mut batch);
    let track: TrackId = mint(&mut batch);
    let pattern: PatternId = mint(&mut batch);
    let note: NoteId = mint(&mut batch);
    let placement: PlacementId = mint(&mut batch);
    let candidate = serde_json::from_value(json!({
        "allocation":batch.candidate_snapshot(&authority).unwrap(),
        "seed":"18446744073709551615",
        "metadata":{"name":"Rack root","description":"Independent authoring root","song_author":"","author":null},
        "default_glide":0.0,"default_tuning":tuning.id(),"tunings":[tuning],
        "sampling":{"samples":[],"maps":[]},
        "patterns":[{"id":pattern,"name":"Pattern","description":"","length":960,
            "notes":[{"id":note,"start":0,"duration":960,"pitch":60,"velocity":0.75,
                "legato":false,"glide":null,"expression":null,"ornament":null,"note_graph":null}],
            "note_order":[note],"node_slots":[],"automation":[],"note_graph":null}],
        "note_graphs":[],"mod_grids":[],"automation_clips":[],
        "placements":[{"pattern":{"id":placement,"pattern":pattern,"track":track,"start":0,
            "length_override":null,"loop_mode":"clip","transpose":0.0,"gain":1.0,"node_bindings":[]}}],
        "transport":{"default_tempo":120.0,"tempo_changes":[],"default_meter":{"numerator":4,"denominator":4},"meter_changes":[],"loop_region":null,"sections":[]},
        "instruments":[],"tracks":[{"instrument":{"id":track,"metadata":{"name":"Track","description":"","color":[1,2,3,255]},"instrument":null,
            "mix":{"volume":1.0,"pan":0.0,"mute":false},"sends":[],"automation":[]}}],
        "master":{"id":master,"volume":1.0,"effects":{"id":master_graph,"nodes":[],"edges":[],"output":null},"effect_order":[]},
        "returns":[],"automation":[],
        "editor":{"focused_instrument":null,"layouts":[],"row_grid":{"rows":64,"ticks_per_row":240},"note_lanes":[]}
    })).unwrap();
    (candidate, CanonicalAssets::default())
}
