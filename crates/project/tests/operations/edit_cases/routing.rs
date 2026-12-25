//! Channels, sends, effects and buses.
use super::*;

pub(super) fn routed() -> RoutingFixture {
    let (mut candidate, assets, _, _) = fixture();
    let authority = AllocationAuthority::open(candidate.allocation.clone());
    let mut batch = authority.begin();
    for index in 0..2 {
        let instrument: InstrumentId = batch.allocate().unwrap();
        let patch: PatchId = batch.allocate().unwrap();
        let channel: ChannelId = batch.allocate().unwrap();
        let patch_graph: GraphId = batch.allocate().unwrap();
        let channel_graph: GraphId = batch.allocate().unwrap();
        candidate.instruments.push(serde_json::from_value(serde_json::json!({
            "id":instrument,"name":format!("Instrument {index}"),"description":"Canonical routing witness","category":"keys","color":null,
            "performance":{"midi_channel":{"omni":{}},"key_range":{"low":0,"high":127},"transpose":0.0,"max_voices":2,
                "allocation_mode":"polyphonic","stealing_strategy":"none","oversampling":"one","unison_detune":0.0,"unison_spread":0.0,
                "velocity_amp_sensitivity":1.0,"velocity_filter_sensitivity":0.0,"tuning":{"kind":"project_default"},"preview_octave":0,"glide_override":null,"sidechain":null},
            "trim":1.0,"patch":{"id":patch,"metadata":{"name":"Owned","version":"1","description":null,"notes":null,"author":null,"color":null,"tags":[]},
                "graph":{"id":patch_graph,"nodes":[],"edges":[],"output":null},"output_trim":1.0},
            "channel":{"id":channel,"mix":{"volume":1.0,"pan":0.0,"mute":false},"inserts":{"id":channel_graph,"nodes":[],"edges":[],"output":null},"insert_order":[]}
        })).unwrap());
    }
    for _ in 0..2 {
        let bus = batch.allocate().unwrap();
        let graph = batch.allocate().unwrap();
        candidate.returns.push(perty_project::document::ReturnBus {
            id: bus,
            metadata: metadata(),
            mix: TrackPerformanceMix {
                volume: UnitValue::try_from(1.0).unwrap(),
                pan: Pan::CENTER,
                mute: false,
            },
            effects: perty_project::graph::GraphDefinition {
                id: graph,
                nodes: vec![],
                edges: vec![],
                output: None,
            },
            effect_order: vec![],
            sends: vec![],
        });
    }
    candidate.allocation = batch.candidate_snapshot(&authority).unwrap();
    let instrument = candidate.instruments[0].id;
    let other_instrument = candidate.instruments[1].id;
    let patch = candidate.instruments[0].patch.id;
    let channel = candidate.instruments[0].channel.id;
    let other_channel = candidate.instruments[1].channel.id;
    let bus = candidate.returns[0].id;
    let other_bus = candidate.returns[1].id;
    let owner = OpenInstanceRegistry::new(OpenInstanceCount::new(1))
        .open(candidate, assets)
        .unwrap();
    RoutingFixture {
        core: ApplicationCore::new(owner, limits()).unwrap(),
        instrument,
        other_instrument,
        patch,
        channel,
        other_channel,
        bus,
        other_bus,
    }
}
#[test]
fn track_channel_instance_patch_sidechain_and_return_routing_commit_one_revision() {
    let mut f = routed();
    let before = f.core.snapshot();
    let track = before.document().data().tracks[0].id();
    let mix = perty_project::document::ChannelMix {
        volume: UnitValue::try_from(0.625).unwrap(),
        pan: Pan::try_from(-0.5).unwrap(),
        mute: true,
    };
    let tap = perty_project::document::AudioTap {
        owner: perty_project::document::AudioTapOwner::Bus(before.document().data().master.id),
        position: perty_project::document::TapPosition::PreEffects,
    };
    let send = perty_project::document::TrackSendBinding {
        target: f.bus,
        level: UnitValue::try_from(0.5).unwrap(),
        pre_fader: true,
        enabled: true,
    };
    let return_mix = TrackPerformanceMix {
        volume: UnitValue::try_from(0.25).unwrap(),
        pan: Pan::try_from(0.5).unwrap(),
        mute: false,
    };
    let return_send = perty_project::document::ReturnSend {
        target: f.other_bus,
        level: UnitValue::try_from(0.125).unwrap(),
        enabled: true,
    };
    let result = f
        .core
        .execute(
            before.revision().expected(),
            AtomicEdit::new(vec![
                ProjectOperation::Track(TrackEdit::BindInstrument {
                    track,
                    instrument: Some(f.instrument),
                }),
                ProjectOperation::Track(TrackEdit::SetSends {
                    track,
                    sends: vec![send.clone()],
                }),
                ProjectOperation::Routing(RoutingEdit::SetChannelMix {
                    instrument: f.instrument,
                    channel: f.channel,
                    mix: mix.clone(),
                }),
                ProjectOperation::Routing(RoutingEdit::SetInstanceTrim {
                    instrument: f.instrument,
                    trim: LinearGain::try_from(Gain::new(0.5).unwrap()).unwrap(),
                }),
                ProjectOperation::Routing(RoutingEdit::SetPatchTrim {
                    instrument: f.instrument,
                    patch: f.patch,
                    trim: LinearGain::try_from(Gain::new(0.75).unwrap()).unwrap(),
                }),
                ProjectOperation::Routing(RoutingEdit::SetSidechain {
                    instrument: f.instrument,
                    tap: Some(tap),
                }),
                ProjectOperation::Routing(RoutingEdit::SetReturnMix {
                    bus: f.bus,
                    mix: return_mix.clone(),
                }),
                ProjectOperation::Routing(RoutingEdit::SetReturnSends {
                    bus: f.bus,
                    sends: vec![return_send.clone()],
                }),
            ]),
        )
        .unwrap();
    assert_eq!(result.effect(), OperationEffect::Complete);
    assert_eq!(result.compile_impact(), CompileImpact::Plan);
    assert!(result.created().is_empty());
    assert_eq!(f.core.history().len(), 1);
    let after = f.core.snapshot();
    let data = after.document().data();
    assert_eq!(
        after.revision().ordinal().as_u64(),
        before.revision().ordinal().as_u64() + 1
    );
    assert_eq!(data.allocation, before.document().data().allocation);
    let Track::Instrument(t) = &data.tracks[0] else {
        panic!()
    };
    assert_eq!(t.instrument, Some(f.instrument));
    assert_eq!(t.sends, vec![send]);
    assert_eq!(data.instruments[0].channel.mix, mix);
    assert_eq!(data.instruments[0].trim.as_gain(), Gain::new(0.5).unwrap());
    assert_eq!(
        data.instruments[0].patch.output_trim.as_gain(),
        Gain::new(0.75).unwrap()
    );
    assert_eq!(data.instruments[0].performance.sidechain, Some(tap));
    assert_eq!(data.returns[0].mix, return_mix);
    assert_eq!(data.returns[0].sends, vec![return_send]);
    assert_eq!(
        data.instruments.iter().find(|i| i.id == f.other_instrument),
        before
            .document()
            .data()
            .instruments
            .iter()
            .find(|i| i.id == f.other_instrument)
    );
    let mut affected = [
        EntityIdentity::of(track),
        EntityIdentity::of(f.instrument),
        EntityIdentity::of(f.patch),
        EntityIdentity::of(f.channel),
        EntityIdentity::of(f.bus),
    ];
    affected.sort();
    assert_eq!(
        result.affected(),
        affected
            .iter()
            .copied()
            .map(AffectedReference::Entity)
            .collect::<Vec<_>>()
    );
}
#[test]
fn wrong_owned_channel_and_invalid_send_roles_refuse_the_whole_routing_edit() {
    let mut f = routed();
    let before = f.core.snapshot();
    let track = before.document().data().tracks[0].id();
    let mix = perty_project::document::ChannelMix {
        volume: UnitValue::try_from(0.5).unwrap(),
        pan: Pan::CENTER,
        mute: false,
    };
    let refused = f
        .core
        .execute(
            before.revision().expected(),
            AtomicEdit::new(vec![
                ProjectOperation::Routing(RoutingEdit::SetInstanceTrim {
                    instrument: f.instrument,
                    trim: LinearGain::try_from(Gain::new(0.5).unwrap()).unwrap(),
                }),
                ProjectOperation::Routing(RoutingEdit::SetChannelMix {
                    instrument: f.instrument,
                    channel: f.other_channel,
                    mix,
                }),
            ]),
        )
        .unwrap();
    assert_unchanged(&f.core, &before, &refused);
    assert_eq!(
        refused.diagnostics()[0].code,
        DiagnosticCode::ReferenceMissing
    );
    assert_eq!(
        refused.diagnostics()[0].path,
        DiagnosticPath::Entity(EntityIdentity::of(f.other_channel))
    );
    let refused = f
        .core
        .execute(
            before.revision().expected(),
            AtomicEdit::single(ProjectOperation::Track(TrackEdit::SetSends {
                track,
                sends: vec![perty_project::document::TrackSendBinding {
                    target: before.document().data().master.id,
                    level: UnitValue::try_from(1.0).unwrap(),
                    pre_fader: false,
                    enabled: true,
                }],
            })),
        )
        .unwrap();
    assert_unchanged(&f.core, &before, &refused);
    assert_eq!(
        refused.diagnostics()[0].code,
        DiagnosticCode::ReferenceMissing
    );
    assert!(f.core.history().is_empty());
}
#[test]
fn an_unchanged_instance_edit_does_not_claim_its_changed_child_channel() {
    let mut f = routed();
    let before = f.core.snapshot();
    let result = f
        .core
        .execute(
            before.revision().expected(),
            AtomicEdit::new(vec![
                ProjectOperation::Routing(RoutingEdit::SetInstanceTrim {
                    instrument: f.instrument,
                    trim: before.document().data().instruments[0].trim,
                }),
                ProjectOperation::Routing(RoutingEdit::SetChannelMix {
                    instrument: f.instrument,
                    channel: f.channel,
                    mix: perty_project::document::ChannelMix {
                        volume: UnitValue::try_from(0.5).unwrap(),
                        pan: Pan::CENTER,
                        mute: false,
                    },
                }),
            ]),
        )
        .unwrap();
    assert_eq!(result.effect(), OperationEffect::Complete);
    assert_eq!(
        result.affected(),
        &[AffectedReference::Entity(EntityIdentity::of(f.channel))]
    );
    assert_eq!(result.compile_impact(), CompileImpact::Controls);
}
#[test]
fn invalid_effect_order_and_guessed_new_edge_targets_publish_nothing() {
    let (mut core, graph, first, second) = pair();
    let before = core.snapshot();
    let prospective =
        EdgeId::try_from(before.document().data().allocation.high_water().as_u64() + 1).unwrap();
    let refused = core
        .execute(
            before.revision().expected(),
            AtomicEdit::new(vec![
                ProjectOperation::Graph(GraphEdit::Connect(connection(graph, first, second))),
                ProjectOperation::Graph(GraphEdit::Disconnect {
                    graph,
                    edge: prospective,
                }),
            ]),
        )
        .unwrap();
    assert_unchanged(&core, &before, &refused);
    assert_eq!(
        refused.diagnostics()[0].code,
        DiagnosticCode::ReferenceMissing
    );
    assert!(core.history().is_empty());
    let refused = core
        .execute(
            before.revision().expected(),
            AtomicEdit::single(ProjectOperation::Graph(GraphEdit::SetEffectOrder {
                graph,
                order: vec![first],
            })),
        )
        .unwrap();
    assert_unchanged(&core, &before, &refused);
    assert_eq!(
        refused.diagnostics()[0].code,
        DiagnosticCode::InvalidOperation
    );
    assert_eq!(
        refused.diagnostics()[0].message,
        format!("effect order for graph {graph} omits node {second}")
    );
}

#[test]
fn unchanged_bus_control_does_not_claim_the_graphs_changed_effect_order() {
    let (mut core, graph, first, second) = pair();
    let before = core.snapshot();
    let result = core
        .execute(
            before.revision().expected(),
            AtomicEdit::new(vec![
                ProjectOperation::Routing(RoutingEdit::SetMasterVolume {
                    master: before.document().data().master.id,
                    volume: before.document().data().master.volume,
                }),
                ProjectOperation::Graph(GraphEdit::SetEffectOrder {
                    graph,
                    order: vec![second, first],
                }),
            ]),
        )
        .unwrap();
    assert_eq!(result.effect(), OperationEffect::Complete);
    assert_eq!(
        result.affected(),
        &[AffectedReference::Entity(EntityIdentity::of(graph))]
    );
    assert_eq!(result.compile_impact(), CompileImpact::Plan);
}

#[test]
fn track_creation_targets_cannot_guess_another_staged_creation() {
    let (mut core, _, _) = core(limits());
    let before = core.snapshot();
    let prospective =
        TrackId::try_from(before.document().data().allocation.high_water().as_u64() + 1).unwrap();
    let result = core
        .execute(
            before.revision().expected(),
            AtomicEdit::new(vec![
                create_track(),
                ProjectOperation::CreateTrack(CreateTrack::Automation {
                    metadata: metadata(),
                    enabled: true,
                    target: Some(TargetOwner::Track(prospective)),
                }),
            ]),
        )
        .unwrap();
    assert_unchanged(&core, &before, &result);
    assert_eq!(
        result.diagnostics()[0].code,
        DiagnosticCode::ReferenceMissing
    );
    assert_eq!(
        result.diagnostics()[0].path,
        DiagnosticPath::Entity(EntityIdentity::of(prospective))
    );
    assert!(core.history().is_empty());
}

#[test]
fn a_return_is_created_with_effects_renamed_and_deleted_only_without_senders() {
    let (mut core, _, _) = core(limits());
    let before = core.snapshot();
    let track = before.document().data().tracks[0].id();
    let run = |core: &mut ApplicationCore, operations| {
        let revision = core.snapshot().revision().expected();
        core.execute(revision, AtomicEdit::new(operations)).unwrap()
    };
    let mix = TrackPerformanceMix {
        volume: UnitValue::try_from(1.0).unwrap(),
        pan: Pan::CENTER,
        mute: false,
    };
    let effect = |description: &str| NodeDraft {
        description: description.into(),
        factory: NativeNodeFactory::Amplifier(AmplifierDefinition {
            level: LinearGain::try_from(Gain::UNITY).unwrap(),
            pan: Pan::CENTER,
            cv_bipolar: false,
        }),
    };
    let created = run(
        &mut core,
        vec![ProjectOperation::CreateReturn(ReturnDraft {
            metadata: metadata(),
            mix: mix.clone(),
            effects: vec![effect("first"), effect("second")],
        })],
    );
    assert_eq!(created.effect(), OperationEffect::Complete);
    assert_eq!(created.compile_impact(), CompileImpact::Plan);
    assert_eq!(created.created().len(), 4, "bus, graph and two effects");
    let snapshot = core.snapshot();
    let bus = &snapshot.document().data().returns[0];
    assert_eq!((&bus.mix, bus.sends.len()), (&mix, 0));
    let order: Vec<_> = bus.effects.nodes.iter().map(|node| node.id).collect();
    assert_eq!(bus.effect_order, order);
    assert_eq!(bus.effects.nodes[1].description, "second");

    let mut renamed = metadata();
    renamed.name = "Room".into();
    let result = run(
        &mut core,
        vec![
            ProjectOperation::Routing(RoutingEdit::SetReturnMetadata {
                bus: bus.id,
                metadata: renamed.clone(),
            }),
            ProjectOperation::Track(TrackEdit::SetSends {
                track,
                sends: vec![perty_project::document::TrackSendBinding {
                    target: bus.id,
                    level: UnitValue::try_from(0.5).unwrap(),
                    pre_fader: false,
                    enabled: true,
                }],
            }),
        ],
    );
    assert_eq!(result.effect(), OperationEffect::Complete);
    let sending = core.snapshot();
    assert_eq!(sending.document().data().returns[0].metadata, renamed);

    let delete = ProjectOperation::Delete(DeleteEntity::Return(bus.id));
    let refused = run(&mut core, vec![delete.clone()]);
    assert_unchanged(&core, &sending, &refused);
    assert_eq!(
        refused.diagnostics()[0].code,
        DiagnosticCode::ReferenceInUse
    );
    let silent = ProjectOperation::Track(TrackEdit::SetSends {
        track,
        sends: vec![],
    });
    let deleted = run(&mut core, vec![silent, delete.clone()]);
    assert_eq!(deleted.effect(), OperationEffect::Complete);
    let after = core.snapshot();
    assert_eq!(
        after.document().data().returns,
        before.document().data().returns
    );
    let missing = run(&mut core, vec![delete]);
    assert_eq!(
        missing.diagnostics()[0].code,
        DiagnosticCode::ReferenceMissing
    );
}
