//! Owner/address products include a valid prepared slot for the other sampler.
use super::*;
use crate::plan::{NoteMagnitudeTarget, NotePreparedBinding, ParameterSlot, PreparedSlot};

fn targets(plan: &CompiledPlan) -> [NoteMagnitudeTarget; 2] {
    let triggers: Vec<_> = plan
        .note_magnitudes()
        .iter()
        .filter(|target| target.magnitude == crate::node::NoteMagnitude::Trigger)
        .copied()
        .collect();
    assert_eq!(triggers.len(), 2);
    [triggers[0], triggers[1]]
}
fn check_plan(plan: &CompiledPlan, foreign: &CompiledPlan, selection: bool) {
    let targets = targets(plan);
    for target in targets {
        let parameter = &plan.parameter_targets()[target.parameter.index()];
        assert!(parameter.sampler_map.is_some());
        assert_eq!(
            plan.sampler_cut_for_row(target.parameter.index()).is_some(),
            selection
        );
        assert_eq!(
            parameter.write_policy,
            if selection {
                crate::plan::ParameterWritePolicy::NoteContext
            } else {
                crate::plan::ParameterWritePolicy::Scalar
            }
        );
    }
    let key = crate::quantities::MidiNote::new(if selection { 62 } else { 60 }).unwrap();
    let velocity = crate::quantities::Velocity::FULL;
    let non_sampler = plan
        .prepared_nodes()
        .iter()
        .position(|node| matches!(node, PreparedNode::Envelope { .. }))
        .unwrap();
    let mut checked = 0;
    let allocations = crate::tests::render_allocation::count_allocs(|| {
        for index in 0..2 {
            let base = targets[index];
            let other = targets[1 - index];
            let pitch = plan
                .note_magnitudes()
                .iter()
                .find(|m| m.node == base.node && m.magnitude == crate::node::NoteMagnitude::Pitch)
                .unwrap();
            for parameter_owner in [plan.id(), foreign.id()] {
                for parameter in [
                    base.parameter.index(),
                    other.parameter.index(),
                    pitch.parameter.index(),
                    plan.parameter_targets().len(),
                    usize::MAX,
                ] {
                    for prepared_owner in [plan.id(), foreign.id()] {
                        for node in [base.node, other.node, NodeSlot::new(usize::MAX)] {
                            for slot in [
                                base.prepared.slot().index(),
                                other.prepared.slot().index(),
                                non_sampler,
                                plan.prepared_nodes().len(),
                                usize::MAX,
                            ] {
                                let mut mixed = base;
                                mixed.parameter = ParameterSlot::new(parameter_owner, parameter);
                                mixed.prepared = NotePreparedBinding::new(
                                    prepared_owner,
                                    node,
                                    PreparedSlot::new(slot),
                                );
                                let valid = parameter_owner == plan.id()
                                    && parameter == base.parameter.index()
                                    && prepared_owner == plan.id()
                                    && node == base.node
                                    && slot == base.prepared.slot().index();
                                let accepted = if selection {
                                    plan.sampler_note_context(&mixed, key, velocity).is_some()
                                } else {
                                    plan.magnitude_value(
                                        &mixed,
                                        key,
                                        velocity,
                                        crate::articulation::NoteLane::FIRST,
                                    )
                                    .is_some()
                                };
                                assert_eq!(
                                    accepted, valid,
                                    "selection={selection}, candidate={mixed:?}, base={base:?}"
                                );
                                checked += 1;
                            }
                        }
                    }
                }
            }
        }
    });
    assert_eq!(allocations, 0);
    assert_eq!(checked, 600);
}
fn check_policy(selection: bool) {
    let (ir, host, _) = fixture_with_policy(selection);
    let plan = compile(&ir, &RenderConfig::new(host)).into_plan().unwrap();
    let foreign = compile(&ir, &RenderConfig::new(host)).into_plan().unwrap();
    check_plan(&plan, &foreign, selection);
}
#[test]
fn sampler_owner_binding_matrix_singleton() {
    check_policy(false);
}
#[test]
fn sampler_owner_binding_matrix_first_match() {
    check_policy(true);
}
