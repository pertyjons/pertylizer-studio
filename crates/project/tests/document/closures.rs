//! Owned copy closures.
use super::*;

#[test]
fn central_owned_closure_uses_root_census_without_following_references() {
    let (candidate, assets, script_node) = saved_script_fixture();
    let document = candidate.validate(&assets).unwrap();
    let data = document.data();
    let table = document.identity_table().unwrap();
    let instrument = &data.instruments[0];
    let mut expected = std::collections::BTreeSet::from([
        EntityIdentity::of(instrument.id),
        EntityIdentity::of(instrument.patch.id),
        EntityIdentity::of(instrument.channel.id),
    ]);
    for graph in [&instrument.patch.graph, &instrument.channel.inserts] {
        expected.insert(EntityIdentity::of(graph.id));
        for node in &graph.nodes {
            expected.insert(EntityIdentity::of(node.id));
            if let NodeDefinition::Script(script) = &node.definition {
                expected.insert(EntityIdentity::of(script.state()));
            }
        }
        expected.extend(graph.edges.iter().map(|edge| EntityIdentity::of(edge.id)));
    }
    let closure = table
        .owned_closure([EntityIdentity::of(instrument.id)])
        .unwrap();
    assert_eq!(
        closure
            .entities()
            .collect::<std::collections::BTreeSet<_>>(),
        expected
    );
    assert!(closure.contains(instrument.id));
    assert!(closure.contains(instrument.patch.id));
    assert!(closure.contains(instrument.channel.id));
    for graph in [&instrument.patch.graph, &instrument.channel.inserts] {
        assert!(closure.contains(graph.id));
        for node in &graph.nodes {
            assert!(closure.contains(node.id));
        }
        for edge in &graph.edges {
            assert!(closure.contains(edge.id));
        }
    }
    assert!(closure.contains(script_node));
    assert!(closure.contains(script_definition(data, script_node).state()));
    assert!(!closure.contains(data.default_tuning));
    for map in data.sampling.maps() {
        assert!(!closure.contains(map.id()));
        for zone in map.zones() {
            assert!(!closure.contains(zone.id()));
            assert!(!closure.contains(zone.sample()));
        }
    }
    for track in &data.tracks {
        assert!(!closure.contains(track.id()));
    }
    assert!(!closure.contains(data.master.id));
    assert!(matches!(
        instrument.performance.sidechain,
        Some(AudioTap {
            owner: AudioTapOwner::Bus(_),
            ..
        })
    ));
    assert!(!data.returns.is_empty());
    for bus in &data.returns {
        assert!(!closure.contains(bus.id));
        assert!(!closure.contains(bus.effects.id));
        for node in &bus.effects.nodes {
            assert!(!closure.contains(node.id));
        }
    }
    for lane in &data.automation {
        assert!(!closure.contains(lane.id));
    }
    for layout in &data.editor.layouts {
        assert!(!closure.contains(layout.id));
        for group in &layout.groups {
            assert!(!closure.contains(group.id));
        }
    }
    // An adapter may explicitly include the associated authored layout; its
    // groups are then owned descendants, while its graph reference adds nothing.
    let layout = &data.editor.layouts[0];
    let combined = table
        .owned_closure([
            EntityIdentity::of(layout.id),
            EntityIdentity::of(instrument.id),
        ])
        .unwrap();
    assert_eq!(combined.roots().count(), 2);
    assert!(combined.contains(layout.id));
    for group in &layout.groups {
        assert!(combined.contains(group.id));
    }
    assert_eq!(
        combined.entities().count(),
        closure.entities().count() + 1 + layout.groups.len()
    );
    let layout_only = table
        .owned_closure([EntityIdentity::of(layout.id)])
        .unwrap();
    assert!(!layout_only.contains(layout.scope.graph().unwrap()));
    assert!(!layout_only.contains(instrument.id));
}
