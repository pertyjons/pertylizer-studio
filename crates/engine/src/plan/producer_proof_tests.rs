//! Deliberately altered cold proof inputs are never rendered.
use super::*;
use crate::{
    compile::{
        RenderConfig, compile,
        post_lowering_tests::{fixture, profile},
    },
    diagnostics::CompileError,
    ir::{ExecutionScope, InternalProducerDeclaration, PlanDeclarations},
    producer_programs::ProducerPrograms,
    time::FrameCount,
};
fn witness(plan: &CompiledPlan, d: &PlanDeclarations, reason: &'static str) {
    let actual = ProducerPrograms::prepare(d, plan);
    assert_eq!(actual, ProducerPrograms::prepare_original(d, plan));
    assert!(matches!(actual,Err(CompileError::ProducerProgram {reason:actual}) if actual==reason));
}
#[test]
fn cold_scope_schedule_and_internal_refusals_keep_parent_priority() {
    let baseline = compile(
        &fixture(0, false, false, false),
        &RenderConfig::new(profile()),
    )
    .into_plan()
    .unwrap();
    let mut authored = fixture(0, true, false, false).declarations().clone();
    // Keep only program 2 (node 4), so no other target can preempt its diagnostic.
    authored
        .runtime_parameters
        .retain(|p| p.entries()[0].node() == crate::ir::NodeId::new(4));
    let mut plan = baseline.clone();
    for (id, scope, _) in &mut plan.authored_state_nodes {
        if *id == crate::ir::NodeId::new(4) {
            *scope = ExecutionScope::Voice;
        }
    }
    witness(
        &plan,
        &authored,
        "runtime target must have Global execution scope",
    );
    let mut plan = baseline.clone();
    let target = plan
        .authored_state_nodes
        .iter()
        .find(|(id, _, _)| *id == crate::ir::NodeId::new(4))
        .unwrap()
        .2;
    for op in &mut plan.ops {
        if let PlanOp::Node(step) = op
            && step.node() == target
        {
            step.role = NodeRole::Local(VoiceInstanceIndex::measured(0));
        }
    }
    witness(
        &plan,
        &authored,
        "producer can influence a voice or shared sum",
    );
    let internal = |node| PlanDeclarations {
        internal_producers: vec![
            InternalProducerDeclaration::periodic_delay_clear(
                crate::ir::NodeId::new(node),
                FrameCount::new(97),
                FrameCount::new(2),
            )
            .unwrap(),
        ],
        ..PlanDeclarations::default()
    };
    witness(
        &baseline,
        &internal(999),
        "internal target node does not exist",
    );
    witness(
        &baseline,
        &internal(2),
        "internal target must be one global native Delay",
    );
    let d = internal(5);
    let mut plan = baseline.clone();
    for (id, scope, _) in &mut plan.authored_state_nodes {
        if *id == crate::ir::NodeId::new(5) {
            *scope = ExecutionScope::Voice;
        }
    }
    witness(&plan, &d, "internal target is not global");
    let mut plan = baseline.clone();
    let duplicate = *plan
        .authored_state_nodes
        .iter()
        .find(|(id, _, _)| *id == crate::ir::NodeId::new(5))
        .unwrap();
    plan.authored_state_nodes.push(duplicate);
    witness(&plan, &d, "internal target must be one global native Delay");
}
