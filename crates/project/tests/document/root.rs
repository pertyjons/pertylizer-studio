//! Round trips, ownership and closed root objects.
use super::*;

#[test]
fn canonical_root_round_trip_needs_no_engine_or_gui_and_preserves_both_mix_stages() {
    let (candidate, assets) = fixture();
    let document = candidate.validate(&assets).unwrap();
    let encoded = serde_json::to_string(&document).unwrap();
    let restored = serde_json::from_str::<ProjectCandidate>(&encoded)
        .unwrap()
        .validate(&assets)
        .unwrap();
    assert_eq!(serde_json::to_string(&restored).unwrap(), encoded);
    let data = restored.data();
    let (Track::Instrument(first), Track::Instrument(second)) = (&data.tracks[0], &data.tracks[1])
    else {
        panic!()
    };
    assert_eq!(first.instrument, second.instrument);
    assert_ne!(first.mix, second.mix);
    assert_ne!(first.sends, second.sends);
    assert_eq!(first.mix.volume, unit(0.25));
    assert_eq!(second.mix.volume, unit(0.75));
    assert_eq!(data.instruments[0].channel.mix.volume, unit(0.9));
    assert_eq!(data.instruments[0].trim, gain(0.8));
    assert_eq!(data.instruments[0].patch.output_trim, gain(0.7));
    assert_eq!(data.seed, Some(ProjectSeed::new(u64::MAX)));
    assert_eq!(
        data.metadata.author.as_ref().unwrap().name,
        "Project author"
    );
    assert_eq!(data.metadata.song_author, "Separate song credit");
    assert_eq!(data.editor.focused_instrument, Some(data.instruments[0].id));
    assert_eq!(data.instruments[0].performance.preview_octave.as_i32(), -2);
    assert!(!encoded.contains("solo"));
    assert!(!encoded.contains("canvas_size"));
    assert!(!encoded.contains("revision"));
    assert!(!encoded.contains("prepared"));
}

#[test]
fn ownership_and_global_ordinal_census_cover_all_integrated_sections() {
    let (candidate, assets) = fixture();
    let document = candidate.validate(&assets).unwrap();
    let data = document.data();
    let identities = document.identity_table().unwrap();
    let instrument = &data.instruments[0];
    identities
        .require_owner(
            instrument.patch.id,
            EntityOwner::Entity(EntityIdentity::of(instrument.id)),
        )
        .unwrap();
    identities
        .require_owner(
            instrument.channel.id,
            EntityOwner::Entity(EntityIdentity::of(instrument.id)),
        )
        .unwrap();
    identities
        .require_owner(
            instrument.patch.graph.id,
            EntityOwner::Entity(EntityIdentity::of(instrument.patch.id)),
        )
        .unwrap();
    identities
        .require_owner(
            data.editor.layouts[0].groups[0].id,
            EntityOwner::Entity(EntityIdentity::of(data.editor.layouts[0].id)),
        )
        .unwrap();
    for ordinal in [
        data.tunings[0].id().as_u64(),
        data.sampling.samples()[0].id().as_u64(),
        data.master.id.as_u64(),
    ] {
        let mut invalid = document.candidate();
        invalid.editor.layouts[0].groups[0].id = GroupId::try_from(ordinal).unwrap();
        assert!(matches!(
            invalid.validate(&assets),
            Err(DocumentError::Identity(
                IdentityTableError::Duplicate { .. }
            ))
        ));
    }
    let mut duplicate_owned_graph = document.candidate();
    let mut copied = duplicate_owned_graph.instruments[0].clone();
    copied.id =
        InstrumentId::try_from(duplicate_owned_graph.allocation.high_water().as_u64() + 1).unwrap();
    // A duplicate root ID is not the issue: raise the saved floor to admit it,
    // while deliberately leaving the purported copy's owned IDs unchanged.
    let mut value = serde_json::to_value(&duplicate_owned_graph.allocation).unwrap();
    value["high_water"] = json!(copied.id.as_u64().to_string());
    duplicate_owned_graph.allocation = serde_json::from_value(value).unwrap();
    duplicate_owned_graph.instruments.push(copied);
    assert!(matches!(
        duplicate_owned_graph.validate(&assets),
        Err(DocumentError::Identity(
            IdentityTableError::Duplicate { .. }
        ))
    ));
}

#[test]
fn missing_wrong_kind_and_wrong_owner_references_refuse_without_changing_old_snapshot() {
    let (candidate, assets) = fixture();
    let document = candidate.validate(&assets).unwrap();
    let before = serde_json::to_string(&document).unwrap();
    let original = serde_json::to_value(&document).unwrap();
    let data = document.data();
    for (path, id) in [
        ("/default_tuning", data.master.id.as_u64()),
        ("/editor/focused_instrument", data.tunings[0].id().as_u64()),
        ("/tracks/0/instrument/instrument", data.master.id.as_u64()),
        (
            "/instruments/0/performance/tuning/tuning",
            data.master.id.as_u64(),
        ),
        (
            "/instruments/0/performance/sidechain/owner/bus",
            data.instruments[0].channel.id.as_u64(),
        ),
        (
            "/automation/0/target/owner/track",
            data.tunings[0].id().as_u64(),
        ),
    ] {
        let mut invalid = original.clone();
        *invalid.pointer_mut(path).unwrap() = json!(id.to_string());
        let invalid: ProjectCandidate = serde_json::from_value(invalid).unwrap();
        assert!(
            matches!(
                invalid.validate(&assets),
                Err(DocumentError::Reference {
                    error: IdentityTableError::KindMismatch { .. },
                    ..
                })
            ),
            "{path}"
        );
    }
    for path in [
        "/default_tuning",
        "/editor/focused_instrument",
        "/tracks/0/instrument/instrument",
    ] {
        let mut invalid = original.clone();
        *invalid.pointer_mut(path).unwrap() = json!(u64::MAX.to_string());
        let invalid: ProjectCandidate = serde_json::from_value(invalid).unwrap();
        assert!(
            matches!(
                invalid.validate(&assets),
                Err(DocumentError::Reference {
                    error: IdentityTableError::Missing(_),
                    ..
                })
            ),
            "{path}"
        );
    }
    for path in [
        "/instruments/0/patch/graph/edges/0/from/node",
        "/editor/layouts/0/groups/0/members/0",
        "/editor/layouts/0/groups/0/outputs/0/node",
    ] {
        let mut invalid = original.clone();
        *invalid.pointer_mut(path).unwrap() = json!(data.master.effects.nodes[0].id);
        let invalid: ProjectCandidate = serde_json::from_value(invalid).unwrap();
        assert!(
            matches!(
                invalid.validate(&assets),
                Err(DocumentError::Reference {
                    error: IdentityTableError::OwnerMismatch { .. },
                    ..
                })
            ),
            "{path}"
        );
    }
    assert_eq!(serde_json::to_string(&document).unwrap(), before);
}

#[test]
fn automation_only_project_needs_no_dummy_instrument_or_channel() {
    let (mut candidate, _) = fixture();
    let Track::Automation(mut track) = candidate.tracks.pop().unwrap() else {
        panic!()
    };
    track.target = None;
    candidate.tracks = vec![Track::Automation(track)];
    candidate.instruments.clear();
    candidate.editor.focused_instrument = None;
    candidate.editor.layouts.clear();
    candidate.sampling = SamplingData::new(vec![], vec![]).unwrap();
    candidate.automation.clear();
    let document = candidate.validate(&CanonicalAssets::default()).unwrap();
    assert!(document.data().instruments.is_empty());
    let encoded = serde_json::to_string(&document.data().tracks[0]).unwrap();
    for absent in ["channel", "instrument", "mix", "meter", "mute", "solo"] {
        assert!(!encoded.contains(absent), "{absent}");
    }
    assert!(encoded.contains("this_target"));
    let mut invalid = serde_json::to_value(&document.data().tracks[0]).unwrap();
    invalid["automation"]["channel"] = json!("1");
    assert!(serde_json::from_value::<Track>(invalid).is_err());
}

#[test]
fn snapshot_normalizes_unordered_graph_pools_and_preserves_authored_orders() {
    let (mut candidate, assets) = fixture();
    let authority = AllocationAuthority::open(candidate.allocation.clone());
    let mut batch = authority.begin();
    let original = &candidate.tunings[0];
    let second = TuningDefinition::new(
        mint(&mut batch),
        "Second definition".into(),
        original.scale().clone(),
        KeyboardMapping::new(
            mint(&mut batch),
            std::array::from_fn(|index| {
                original
                    .mapping()
                    .degree_at(MidiNote::new(u8::try_from(index).unwrap()).unwrap())
            }),
        ),
        original.reference_key(),
        original.reference_frequency(),
        None,
    )
    .unwrap();
    candidate.tunings.push(second);
    let patch = &mut candidate.instruments[0].patch.graph;
    patch.edges.push(GraphEdge {
        id: mint(&mut batch),
        from: GraphEndpoint {
            node: patch.nodes[0].id,
            port: port("out"),
        },
        to: GraphEndpoint {
            node: patch.nodes[1].id,
            port: port("cv"),
        },
    });
    let extra = amplifier(&mut batch);
    let channel = &mut candidate.instruments[0].channel;
    channel.insert_order.insert(0, extra.id);
    channel.inserts.nodes.push(extra);
    candidate.allocation = batch.candidate_snapshot(&authority).unwrap();
    let expected = candidate.clone().validate(&assets).unwrap();
    let mut reordered = candidate;
    reordered.instruments[0].patch.graph.nodes.reverse();
    reordered.instruments[0].patch.graph.edges.reverse();
    reordered.tunings.reverse();
    reordered.editor.layouts[0].nodes.reverse();
    let reordered = reordered.validate(&assets).unwrap();
    assert_eq!(
        serde_json::to_string(&reordered).unwrap(),
        serde_json::to_string(&expected).unwrap()
    );
    let mut tracks = expected.candidate();
    tracks.tracks.swap(0, 1);
    let tracks = tracks.validate(&assets).unwrap();
    assert_ne!(
        serde_json::to_string(&tracks).unwrap(),
        serde_json::to_string(&expected).unwrap()
    );
    assert_eq!(tracks.data().tracks[0].id(), expected.data().tracks[1].id());
    assert_eq!(tracks.data().editor, expected.data().editor);
    let mut chain = expected.candidate();
    chain.instruments[0].channel.insert_order.reverse();
    let chain = chain.validate(&assets).unwrap();
    assert_ne!(
        serde_json::to_string(&chain).unwrap(),
        serde_json::to_string(&expected).unwrap()
    );
    assert_eq!(
        chain.data().instruments[0].channel.inserts.nodes,
        expected.data().instruments[0].channel.inserts.nodes
    );
}

#[test]
fn root_asset_closure_failure_and_chain_order_errors_preserve_existing_document() {
    let (candidate, assets) = fixture();
    let document = candidate.validate(&assets).unwrap();
    let before = serde_json::to_string(&document).unwrap();
    assert!(matches!(
        document.candidate().validate(&CanonicalAssets::default()),
        Err(DocumentError::Sampling(_))
    ));
    let mut invalid = document.candidate();
    let expected_graph = invalid.instruments[0].channel.inserts.id;
    let expected_node = invalid.instruments[0]
        .channel
        .inserts
        .nodes
        .iter()
        .map(|entry| entry.id)
        .min()
        .unwrap();
    invalid.instruments[0].channel.insert_order.clear();
    assert!(matches!(
        invalid.validate(&assets),
        Err(DocumentError::MissingOrderedEffect {graph,node}) if graph == expected_graph && node == expected_node
    ));
    let mut invalid = document.candidate();
    invalid
        .master
        .effect_order
        .push(invalid.master.effect_order[0]);
    assert!(matches!(
        invalid.validate(&assets),
        Err(DocumentError::InsertOrder)
    ));
    let mut invalid = document.candidate();
    let expected_graph = invalid.returns[0].effects.id;
    let expected_node = invalid.returns[0]
        .effects
        .nodes
        .iter()
        .map(|entry| entry.id)
        .min()
        .unwrap();
    invalid.returns[0].effect_order.clear();
    assert!(matches!(
        invalid.validate(&assets),
        Err(DocumentError::MissingOrderedEffect {graph,node}) if graph == expected_graph && node == expected_node
    ));
    let mut invalid = document.candidate();
    let Track::Instrument(track) = &mut invalid.tracks[0] else {
        panic!()
    };
    track.sends[0].target = invalid.master.id;
    assert!(matches!(
        invalid.validate(&assets),
        Err(DocumentError::SendRole(_))
    ));
    assert_eq!(serde_json::to_string(&document).unwrap(), before);
}
