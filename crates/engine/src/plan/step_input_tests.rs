use super::step_input_original::OriginalNodeStep;
use super::*;
use crate::{
    compile::storage::{
        NodeStepStorageQuote, PreparationEntries, PreparationStage, PreparationStorageError, faults,
    },
    tests::render_allocation::measure_allocations,
};
fn pair(
    inputs: [Option<BufferSlot>; MAX_INPUTS],
    layout: ChannelLayout,
    in_place: bool,
) -> (NodeStep, OriginalNodeStep) {
    let build = |inputs| {
        NodeStep::new(
            crate::node::kernels::GAIN,
            NodeSlot::new(11),
            PreparedSlot::new(9),
            BufferSlot::new(3),
            layout,
            inputs,
            in_place,
        )
        .unwrap()
    };
    let old = OriginalNodeStep::new(
        crate::node::kernels::GAIN,
        NodeSlot::new(11),
        PreparedSlot::new(9),
        BufferSlot::new(3),
        layout,
        inputs,
        in_place,
    );
    (build(inputs), old)
}
fn same(actual: &NodeStep, old: &OriginalNodeStep) {
    assert!(actual.kernel().is_same(old.kernel));
    assert_eq!(actual.node(), old.node);
    assert_eq!(actual.prepared(), old.prepared);
    assert_eq!(actual.out(), old.out);
    assert_eq!(actual.out_layout(), old.out_layout);
    assert_eq!(actual.inputs(), &old.io.inputs);
    assert_eq!(actual.bindings(), &old.io.bindings);
    assert_eq!(actual.order(), &old.io.order);
    assert_eq!(actual.in_place_safe(), old.in_place_safe);
    assert_eq!(actual.role(), old.role);
    assert_eq!(
        format!("{actual:?}"),
        format!("{old:?}").replacen("OriginalNodeStep", "NodeStep", 1)
    );
}
#[test]
fn complete_constructor_remap_alias_order_and_debug_match_original_box_owner() {
    let patterns = [
        [None; MAX_INPUTS],
        [Some(BufferSlot::new(3)); MAX_INPUTS],
        std::array::from_fn(|n| Some(BufferSlot::new(n % 4))),
        std::array::from_fn(|n| {
            if n % 3 == 0 {
                None
            } else {
                Some(BufferSlot::new(n))
            }
        }),
        std::array::from_fn(|n| Some(BufferSlot::new(n))),
    ];
    let regions: Vec<_> = (0..MAX_INPUTS + 1)
        .map(|n| BufferRegion::new((MAX_INPUTS - n) * 256, 64).unwrap())
        .collect();
    for inputs in patterns {
        for layout in [ChannelLayout::Mono, ChannelLayout::Stereo] {
            for in_place in [false, true] {
                let (mut actual, mut old) = pair(inputs, layout, in_place);
                same(&actual, &old);
                let old_copy = old.clone();
                assert_eq!(old, old_copy);
                assert_eq!(actual, actual.clone());
                for role in [
                    NodeRole::Global,
                    NodeRole::SharedSum,
                    NodeRole::Local(VoiceInstanceIndex::measured(2)),
                ] {
                    actual.role = role;
                    old.role = role;
                    same(&actual, &old);
                    for out in [
                        BufferSlot::new(0),
                        BufferSlot::new(3),
                        BufferSlot::new(MAX_INPUTS),
                    ] {
                        actual.remap(out, inputs, &regions);
                        old.remap(out, inputs, &regions);
                        same(&actual, &old);
                    }
                }
            }
        }
    }
}
#[test]
fn exact_one_record_backing_layout_quote_and_single_fault() {
    assert_eq!(size_of::<NodeStep>(), size_of::<OriginalNodeStep>());
    assert_eq!(align_of::<NodeStep>(), align_of::<OriginalNodeStep>());
    assert_eq!(
        size_of::<Box<StepInputs>>(),
        size_of::<Box<[StepInputs; 1]>>()
    );
    assert_eq!(
        size_of::<Option<Box<StepInputs>>>(),
        size_of::<Option<Box<[StepInputs; 1]>>>()
    );
    assert_eq!(
        std::alloc::Layout::new::<StepInputs>(),
        std::alloc::Layout::new::<[StepInputs; 1]>()
    );
    let mut quote = None;
    assert_eq!(
        measure_allocations(
            || quote = Some(NodeStepStorageQuote::for_steps(PreparationEntries::new(1)).unwrap())
        )
        .count_total,
        0
    );
    let quote = quote.unwrap();
    assert_eq!(quote.backing_bound().get(), NodeStep::input_bytes());
    let build = || {
        NodeStep::new(
            crate::node::kernels::GAIN,
            NodeSlot::new(1),
            PreparedSlot::new(2),
            BufferSlot::new(3),
            ChannelLayout::Stereo,
            [None; MAX_INPUTS],
            true,
        )
    };
    let mut held = None;
    let info = measure_allocations(|| held = Some(build().unwrap()));
    assert_eq!(info.count_total, 1);
    assert_eq!(info.bytes_max, quote.backing_bound().get());
    assert_eq!(info.bytes_current, i64::try_from(info.bytes_max).unwrap());
    assert_eq!(
        held.unwrap().input_storage_bytes().unwrap(),
        quote.backing_bound()
    );
    for once in [false, true] {
        let mut result = None;
        let info = measure_allocations(|| {
            result = Some(if once {
                faults::once_after(PreparationStage::Lowering, 0, build)
            } else {
                faults::after(PreparationStage::Lowering, 0, build)
            })
        });
        assert_eq!(
            result.unwrap(),
            Err(PreparationStorageError::Allocation {
                stage: PreparationStage::Lowering,
                role: "step input bindings"
            })
        );
        assert_eq!(info.count_total, 0);
        assert_eq!(info.bytes_current, 0);
        assert!(faults::once_after(PreparationStage::Lowering, 1, build).is_ok());
    }
    assert_eq!(
        measure_allocations(|| assert!(matches!(
            NodeStepStorageQuote::for_steps(PreparationEntries::new(usize::MAX)),
            Err(PreparationStorageError::Layout {
                stage: PreparationStage::Lowering
            })
        )))
        .count_total,
        0
    );
}
#[test]
fn one_shot_and_sticky_faults_are_distinct_and_restore_nested_scope() {
    use crate::compile::storage::StorageContext;
    let s = StorageContext::new(PreparationStage::Lowering);
    faults::once_after(PreparationStage::Lowering, 0, || {
        assert!(s.reserve::<NodeSlot>(1, "first").is_err());
        assert!(s.reserve::<NodeSlot>(1, "second").is_ok());
    });
    faults::after(PreparationStage::Lowering, 0, || {
        faults::once_after(PreparationStage::Lowering, 1, || {
            assert!(s.reserve::<NodeSlot>(1, "nested first").is_ok());
            assert!(s.reserve::<NodeSlot>(1, "nested second").is_err());
            assert!(s.reserve::<NodeSlot>(1, "nested third").is_ok());
        });
        assert!(s.reserve::<NodeSlot>(1, "outer first").is_err());
        assert!(s.reserve::<NodeSlot>(1, "outer second").is_err());
    });
    assert!(s.reserve::<NodeSlot>(1, "restored").is_ok());
}
