//! Node slots of patterns, and what placements bind to them.
use super::*;
use perty_project::timeline::{NodeBinding, PatternPlacement, Placement};

struct Slots {
    core: ApplicationCore,
    pattern: PatternId,
    /// The first clip plays instrument 0 and the second one plays instrument 1.
    clips: [PlacementId; 2],
    modules: [NodeId; 2],
}

fn placed(snapshot: &ProjectSnapshot) -> Vec<&PatternPlacement> {
    (snapshot.document().data().placements.iter())
        .filter_map(|placement| match placement {
            Placement::Pattern(placement) => Some(placement),
            Placement::Automation(_) => None,
        })
        .collect()
}

/// One pattern on two tracks with an instrument each.
fn slots() -> Slots {
    let mut f = routed();
    let draft = Box::new(instrument_factory(&f));
    let before = f.core.snapshot();
    let _ = run(
        &mut f.core,
        vec![
            ProjectOperation::CreateInstrument(draft.clone()),
            ProjectOperation::CreateInstrument(draft),
            placement(&before, TrackTarget::CreatedBy(OperationPosition::new(1))),
        ],
    );
    let snapshot = f.core.snapshot();
    let data = snapshot.document().data();
    let made = data.instruments.last_chunk::<2>().unwrap();
    let clips = placed(&snapshot);
    assert_eq!(clips.len(), 2);
    let _ = run(
        &mut f.core,
        vec![ProjectOperation::Track(TrackEdit::BindInstrument {
            track: clips[0].track,
            instrument: Some(made[0].id),
        })],
    );
    Slots {
        pattern: data.patterns[0].id,
        clips: [clips[0].id, clips[1].id],
        modules: [0, 1].map(|index| made[index].patch.graph.nodes[0].id),
        core: f.core,
    }
}

fn execute(core: &mut ApplicationCore, edits: Vec<ProjectOperation>) -> OperationResult {
    let expected = core.snapshot().revision().expected();
    core.execute(expected, AtomicEdit::new(edits)).unwrap()
}
fn run(core: &mut ApplicationCore, edits: Vec<ProjectOperation>) -> OperationResult {
    let result = execute(core, edits);
    assert_eq!(
        result.effect(),
        OperationEffect::Complete,
        "{:?}",
        result.diagnostics()
    );
    result
}
fn refuse(core: &mut ApplicationCore, edits: Vec<ProjectOperation>, code: DiagnosticCode) {
    let before = core.snapshot();
    let result = execute(core, edits);
    assert_unchanged(core, &before, &result);
    assert_eq!(result.diagnostics()[0].code, code);
}

impl Slots {
    fn draft(&self, nodes: [Option<NodeId>; 2]) -> NodeSlotDraft {
        NodeSlotDraft {
            pattern: self.pattern,
            name: "Amplifier".into(),
            bindings: (self.clips.into_iter().zip(nodes))
                .map(|(placement, node)| SlotBinding { placement, node })
                .collect(),
            parameter: ParameterSelector::Native(key("level")),
            points: clip_points(),
        }
    }
    fn create(&mut self, nodes: [Option<NodeId>; 2]) -> (NodeBindingSlotId, AutomationLaneId) {
        let draft = self.draft(nodes);
        let _ = run(&mut self.core, vec![slot_edit(draft)]);
        let snapshot = self.core.snapshot();
        let pattern = &snapshot.document().data().patterns[0];
        (
            pattern.node_slots.last().unwrap().id,
            pattern.automation.last().unwrap().id,
        )
    }
    fn bound(&self, clip: usize) -> Vec<NodeBinding> {
        placed(&self.core.snapshot())[clip].node_bindings.clone()
    }
    fn delete(&self, lane: AutomationLaneId) -> ProjectOperation {
        ProjectOperation::Delete(DeleteEntity::AutomationLane {
            owner: AutomationLaneOwner::Pattern(self.pattern),
            lane,
        })
    }
    fn remove(&self, slot: NodeBindingSlotId) -> ProjectOperation {
        ProjectOperation::Automation(AutomationEdit::DeleteSlot {
            pattern: self.pattern,
            slot,
        })
    }
}
fn slot_edit(draft: NodeSlotDraft) -> ProjectOperation {
    ProjectOperation::Automation(AutomationEdit::CreateSlot(draft))
}
fn bind(placement: PlacementId, slot: NodeBindingSlotId, node: Option<NodeId>) -> ProjectOperation {
    ProjectOperation::Automation(AutomationEdit::BindSlot {
        placement,
        slot,
        node,
    })
}

#[test]
fn a_slot_its_lane_and_every_binding_are_one_edit() {
    let mut s = slots();
    let before = s.core.snapshot();
    let draft = s.draft([Some(s.modules[0]), None]);
    let result = run(&mut s.core, vec![slot_edit(draft)]);
    let after = s.core.snapshot();
    let pattern = &after.document().data().patterns[0];
    let (slot, lane) = (&pattern.node_slots[0], &pattern.automation[0]);
    assert_eq!(slot.name, "Amplifier");
    assert_eq!(lane.points, clip_points());
    assert_eq!(
        lane.target,
        RelativeTarget::Node {
            slot: slot.id,
            parameter: ParameterSelector::Native(key("level")),
        }
    );
    let bound = |node| {
        vec![NodeBinding {
            slot: slot.id,
            node,
        }]
    };
    assert_eq!(s.bound(0), bound(Some(s.modules[0])));
    assert_eq!(s.bound(1), bound(None));
    assert_eq!(result.compile_impact(), CompileImpact::Plan);
    assert_eq!(
        result.created(),
        &[EntityIdentity::of(slot.id), EntityIdentity::of(lane.id)]
    );
    let affected: BTreeSet<_> = result.affected().iter().copied().collect();
    let expected = [
        EntityIdentity::of(slot.id),
        EntityIdentity::of(lane.id),
        EntityIdentity::of(s.pattern),
        EntityIdentity::of(s.clips[0]),
        EntityIdentity::of(s.clips[1]),
    ];
    assert_eq!(affected, expected.map(AffectedReference::Entity).into());
    let old = &before.document().data().patterns[0];
    assert_eq!(
        (&pattern.notes, &pattern.note_order),
        (&old.notes, &old.note_order)
    );
    assert_compound_history_round_trip(&mut s.core, &before, &after);
}

#[test]
fn a_new_slot_refuses_missing_repeated_unknown_and_foreign_bindings() {
    let mut s = slots();
    let whole = s.draft([Some(s.modules[0]), None]);
    let mut cases = vec![];
    let mut draft = whole.clone();
    draft.bindings.pop();
    cases.push((draft, DiagnosticCode::InvalidOperation));
    let mut draft = whole.clone();
    draft.bindings.push(draft.bindings[0]);
    cases.push((draft, DiagnosticCode::InvalidOperation));
    let mut draft = whole.clone();
    draft.bindings[1].placement = PlacementId::try_from(1_000_000).unwrap();
    cases.push((draft, DiagnosticCode::ReferenceMissing));
    // The module of the other clip's instrument.
    let mut draft = whole.clone();
    draft.bindings[0].node = Some(s.modules[1]);
    cases.push((draft, DiagnosticCode::ReferenceMissing));
    let mut draft = whole.clone();
    draft.bindings[0].node = Some(NodeId::try_from(1_000_000).unwrap());
    cases.push((draft, DiagnosticCode::ReferenceMissing));
    let mut draft = whole;
    draft.pattern = PatternId::try_from(1_000_000).unwrap();
    cases.push((draft, DiagnosticCode::ReferenceMissing));
    for (draft, code) in cases {
        refuse(&mut s.core, vec![slot_edit(draft)], code);
    }
}

#[test]
fn a_clip_can_bind_its_own_modules_and_always_be_unbound() {
    let mut s = slots();
    let (slot, _) = s.create([Some(s.modules[0]), None]);
    let [first, second] = s.clips;
    let [own, other] = s.modules;
    let before = s.core.snapshot();
    let result = run(&mut s.core, vec![bind(second, slot, Some(other))]);
    assert_eq!(
        result.affected(),
        &[AffectedReference::Entity(EntityIdentity::of(second))]
    );
    assert_eq!(s.bound(0)[0].node, Some(own));
    assert_eq!(s.bound(1)[0].node, Some(other));
    let after = s.core.snapshot();
    assert_compound_history_round_trip(&mut s.core, &before, &after);

    let missing = DiagnosticCode::ReferenceMissing;
    refuse(&mut s.core, vec![bind(second, slot, Some(own))], missing);
    let unknown = NodeBindingSlotId::try_from(1_000_000).unwrap();
    refuse(&mut s.core, vec![bind(first, unknown, None)], missing);

    // Without an instrument the old module is foreign, and can still be unbound.
    let track = placed(&s.core.snapshot())[0].track;
    let _ = run(
        &mut s.core,
        vec![ProjectOperation::Track(TrackEdit::BindInstrument {
            track,
            instrument: None,
        })],
    );
    refuse(&mut s.core, vec![bind(first, slot, Some(own))], missing);
    let _ = run(&mut s.core, vec![bind(first, slot, None)]);
    assert_eq!(s.bound(0)[0].node, None);
}

#[test]
fn a_slot_goes_with_its_last_lane_and_every_binding() {
    let mut s = slots();
    let (kept, _) = s.create([None, None]);
    let (slot, lane) = s.create([Some(s.modules[0]), Some(s.modules[1])]);
    let used = vec![s.remove(slot)];
    refuse(&mut s.core, used, DiagnosticCode::ReferenceInUse);

    let before = s.core.snapshot();
    // The order does not matter. Only the complete edit counts.
    let both = vec![s.remove(slot), s.delete(lane)];
    let _ = run(&mut s.core, both);
    let after = s.core.snapshot();
    let pattern = &after.document().data().patterns[0];
    assert_eq!(pattern.node_slots.len(), 1);
    assert_eq!(pattern.node_slots[0].id, kept);
    assert_eq!(pattern.automation.len(), 1);
    for clip in [0, 1] {
        assert_eq!(
            s.bound(clip),
            [NodeBinding {
                slot: kept,
                node: None
            }]
        );
    }
    assert_compound_history_round_trip(&mut s.core, &before, &after);
    let gone = vec![s.remove(slot)];
    refuse(&mut s.core, gone, DiagnosticCode::ReferenceMissing);
}

/// Identities are given out in order, so a caller could foresee those of an edit.
#[test]
fn identities_made_in_the_same_edit_cannot_be_guessed() {
    let mut s = slots();
    let next = |s: &Slots, offset: u64| {
        let data = s.core.snapshot();
        data.document().data().allocation.high_water().as_u64() + offset
    };
    let snapshot = s.core.snapshot();
    let track = TrackTarget::Existing(placed(&snapshot)[1].track);
    let mut draft = s.draft([None, None]);
    draft.bindings.push(SlotBinding {
        placement: PlacementId::try_from(next(&s, 1)).unwrap(),
        node: None,
    });
    let place = placement(&snapshot, track);
    let missing = DiagnosticCode::ReferenceMissing;
    refuse(&mut s.core, vec![place.clone(), slot_edit(draft)], missing);

    let mut place = place;
    let ProjectOperation::PlaceClip(clip) = &mut place else {
        panic!()
    };
    clip.node_bindings.push(NodeBinding {
        slot: NodeBindingSlotId::try_from(next(&s, 1)).unwrap(),
        node: None,
    });
    let create = slot_edit(s.draft([None, None]));
    refuse(&mut s.core, vec![create, place], missing);
}
