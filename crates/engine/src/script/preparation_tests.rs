use super::*;
use crate::{
    compile::{
        RenderConfig, compile,
        post_lowering_tests::{fixture, profile},
        storage::{PreparationStage, PreparationStorageError, faults},
    },
    ir::{NodeId, parameters},
    quantities::{ChannelLayout, ParameterValue},
    tests::render_allocation::measure_allocations,
};
#[test]
fn all_binding_forms_full_records_and_first_span_errors_match_parent() {
    let ir = fixture(0, false, false, false);
    let plan = compile(&ir, &RenderConfig::new(profile()))
        .into_plan()
        .unwrap();
    for domain in [
        ScriptDomain::Control,
        ScriptDomain::Audio(ChannelLayout::Mono),
        ScriptDomain::Audio(ChannelLayout::Stereo),
    ] {
        let mut identity = ScriptIdentity::new(
            NodeId::new(100),
            ScriptStateId::new(9),
            ProjectSeed::new(11),
        );
        let mut program = match domain {
            ScriptDomain::Control => identity.compile_control(
                "out = sr * 0.25",
                profile().capabilities().sample_rate(),
                &[],
            ),
            ScriptDomain::Audio(layout) => identity.compile_audio(
                "out = sr * 0.25",
                profile().capabilities().sample_rate(),
                layout,
                &[],
            ),
            _ => unreachable!(),
        }
        .unwrap();
        program.inputs = vec![
            ProgramInput::FirstSample,
            ProgramInput::SampleRate,
            ProgramInput::ControlRate,
            ProgramInput::External(ScriptSource::Constant(ParameterValue::ONE)),
            ProgramInput::External(ScriptSource::Signal {
                node: NodeId::new(1),
                port: crate::ir::PortId::FIRST,
            }),
            ProgramInput::External(ScriptSource::AudioSignal {
                node: NodeId::new(1),
                port: crate::ir::PortId::FIRST,
                layout: ChannelLayout::Mono,
                channel: ScriptChannel::Left,
            }),
            ProgramInput::External(ScriptSource::Parameter {
                node: NodeId::new(2),
                parameter: parameters::TRIM_LEVEL,
                read: ParameterRead::Base,
            }),
        ];
        program.inputs.extend([
            ProgramInput::Local(crate::node::kernels::ControlIndex::new(0)),
            ProgramInput::NoteField(perty_script::NoteField::Pitch),
            ProgramInput::NoteField(perty_script::NoteField::Vel),
            ProgramInput::NoteField(perty_script::NoteField::Dur),
            ProgramInput::NoteField(perty_script::NoteField::Tick),
        ]);
        program.spans = (0..u32::try_from(program.inputs.len()).unwrap())
            .map(|n| perty_script::span::Span::new(n, n + 1))
            .collect();
        let expected = program.prepare_original(&ir, &plan);
        let mut actual = None;
        let info = measure_allocations(|| actual = Some(program.prepare(&ir, &plan)));
        let actual = actual.unwrap();
        assert_eq!(actual, expected);
        let actual = actual.unwrap();
        assert_eq!(
            info.bytes_current,
            i64::try_from(actual.storage_backing_bytes().unwrap().get()).unwrap()
        );
        assert_eq!(
            info.bytes_max,
            program.preparation_backing_bound().unwrap().get()
        );
        let roles = ["Script inputs", "Script bytecode", "Script constants"];
        for (rank, role) in roles.into_iter().enumerate() {
            let mut result = None;
            let info = measure_allocations(|| {
                result = Some(faults::after(PreparationStage::Finalization, rank, || {
                    program.prepare(&ir, &plan)
                }))
            });
            assert!(
                matches!(result.unwrap(),Err(crate::diagnostics::CompileError::PreparationStorage(PreparationStorageError::Allocation {stage:PreparationStage::Finalization,role:actual})) if actual==role)
            );
            assert_eq!(info.bytes_current, 0);
        }
        assert_eq!(
            faults::after(PreparationStage::Finalization, roles.len(), || program
                .prepare(&ir, &plan)),
            program.prepare_original(&ir, &plan)
        );
        for (index, node) in [(1, 777), (3, 888)] {
            program.inputs[index] = ProgramInput::External(ScriptSource::Parameter {
                node: NodeId::new(node),
                parameter: parameters::TRIM_LEVEL,
                read: ParameterRead::PreviousResolved,
            });
        }
        assert_eq!(
            program.prepare(&ir, &plan),
            program.prepare_original(&ir, &plan)
        );
        assert!(
            matches!(program.prepare(&ir,&plan),Err(crate::diagnostics::CompileError::ScriptBinding {span,reason:ScriptBindingFault::MissingParameter {source_node,..},..}) if span==program.spans[1] && source_node==NodeId::new(777))
        );
    }
}
#[test]
fn stateful_script_copies_counts_and_prices_lengths_beside_surplus_source_capacity() {
    let ir = fixture(0, false, false, false);
    let plan = compile(&ir, &RenderConfig::new(profile()))
        .into_plan()
        .unwrap();
    let mut program = ScriptIdentity::new(
        NodeId::new(100),
        ScriptStateId::new(9),
        ProjectSeed::new(11),
    )
    .compile_control(
        "state y = 0\ny = y + sr\nout = y",
        profile().capabilities().sample_rate(),
        &[],
    )
    .unwrap();
    assert!(program.code.source_count() > 0);
    assert!(program.code.state_count() > 0);
    let mut code = Vec::with_capacity(program.code.code().len() + 17);
    code.extend_from_slice(program.code.code());
    let mut constants = Vec::with_capacity(program.code.constants().len() + 23);
    constants.extend_from_slice(program.code.constants());
    let expected = [
        std::alloc::Layout::array::<perty_script::RegOp>(code.capacity()).unwrap(),
        std::alloc::Layout::array::<f32>(constants.capacity()).unwrap(),
    ];
    program.code = program.code.clone_with_backings(code, constants);
    assert_eq!(program.code.storage_layouts(), Some(expected));
    let original = program.prepare_original(&ir, &plan).unwrap();
    let mut actual = None;
    let info = measure_allocations(|| actual = Some(program.prepare(&ir, &plan).unwrap()));
    let actual = actual.unwrap();
    assert_eq!(actual, original);
    assert_eq!(
        info.bytes_max,
        program.preparation_backing_bound().unwrap().get()
    );
    assert_eq!(
        info.bytes_current,
        i64::try_from(actual.storage_backing_bytes().unwrap().get()).unwrap()
    );
}
