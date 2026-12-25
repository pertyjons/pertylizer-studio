use super::*;
use crate::{
    compile::storage::{PreparationStage, PreparationStorageError, faults},
    host::mixed_targets::{storage_controller_plan, storage_controller_routes},
    quantities::{MidiNote, PreparedBytes, Velocity},
    schedule::{AdmittedCompiledStream, CompiledPayload, PlanEvent},
};
fn binding(plan: CompiledPlan, controllers: bool) -> MixedTargetAdmission {
    let note = plan.resolve_note(crate::ir::NodeId::new(2)).unwrap();
    let key = MidiNote::new(60).unwrap();
    let events = [
        PlanEvent::new(
            PlanPosition::ZERO,
            CompiledPayload::NoteOn {
                slot: note,
                key,
                velocity: Velocity::FULL,
            },
        ),
        PlanEvent::new(
            PlanPosition::new(128),
            CompiledPayload::NoteOff { slot: note, key },
        ),
    ];
    let stream = AdmittedCompiledStream::admit(&plan, &events).unwrap();
    let routes = if controllers {
        storage_controller_routes(&plan)
            .into_iter()
            .map(|route| route.seeded(crate::quantities::NormalizedValue::FULL))
            .collect()
    } else {
        Vec::new()
    };
    MixedTargetAdmission::admit_with_controllers(plan, stream, note, routes).unwrap()
}
fn anchor() -> StreamAnchor {
    StreamAnchor::new(SampleTime::ZERO, PlanPosition::ZERO)
}
#[test]
fn composed_quote_is_pure_and_covers_actual_peak_and_all_retained_views() {
    for (plan, routes) in [
        (crate::identity::grouped_plan_for_tests(), false),
        (crate::identity::grouped_mixed_groups_plan(), false),
        (storage_controller_plan(), false),
        (storage_controller_plan(), true),
    ] {
        let binding = binding(plan, routes);
        let mut quote = None;
        assert_eq!(
            crate::tests::render_allocation::count_allocs(|| {
                quote = Some(MixedStreamStorageQuote::for_binding(&binding).unwrap());
            }),
            0
        );
        let quote = quote.unwrap();
        let policy = crate::identity::IdentityGroupStorageQuote::for_plan(binding.plan())
            .unwrap()
            .retained_view_backing_bound();
        let freed_controller = if storage::controller_views() == 0 {
            binding.controller_view_backing_bytes().unwrap()
        } else {
            PreparedBytes::NONE
        };
        let mut pair = None;
        let measured = crate::tests::render_allocation::measure_allocations(|| {
            pair = Some(
                faults::after(PreparationStage::MixedStream, 2, || {
                    MixedStreamControl::open(binding, anchor())
                })
                .unwrap(),
            );
        });
        let (control, audio) = pair.unwrap();
        assert!(Arc::ptr_eq(&control.partition, &audio.partition));
        assert_eq!(Arc::strong_count(&control.partition), 3);
        #[cfg(any(
            all(test, feature = "simulated-ingress"),
            feature = "mixed-transfer-rehearsal"
        ))]
        {
            assert!(Arc::ptr_eq(&control.controllers, &audio.controllers));
            assert_eq!(Arc::strong_count(&control.controllers), 2);
        }
        assert!(measured.bytes_max <= quote.construction_backing_bound().get());
        // Two source policy views share one physical allocation; every view is
        // nevertheless charged. Featureless open drops its inherited controller Arc.
        assert_eq!(
            i128::from(measured.bytes_current)
                + i128::from(freed_controller.get())
                + i128::from(policy.get()),
            i128::from(quote.retained_new_backing_bound().get())
        );
        assert_eq!(
            control.retained_backing_bytes().unwrap().get()
                + audio.retained_backing_bytes().unwrap().get(),
            quote.retained_backing_bound().get()
        );
        assert_eq!(
            audio.compiled_tokens.len(),
            audio.compiled_tokens.capacity()
        );
        assert_eq!(audio.compiled_ended.len(), audio.compiled_ended.capacity());
    }
}
#[test]
fn both_compiled_buffer_failures_return_the_original_binding_and_free_new_owners() {
    for after in 0..2 {
        let original = binding(crate::identity::grouped_mixed_groups_plan(), false);
        let before = format!("{original:?}");
        let quote = MixedStreamStorageQuote::for_binding(&original).unwrap();
        let mut refused = None;
        let measured = crate::tests::render_allocation::measure_allocations(|| {
            refused = Some(
                faults::after(PreparationStage::MixedStream, after, || {
                    MixedStreamControl::open(original, anchor())
                })
                .unwrap_err(),
            );
        });
        let refused = refused.unwrap();
        assert!(measured.bytes_max <= quote.construction_backing_bound().get());
        assert!(matches!(
            refused.0,
            MixedStreamOpenError::Compile(crate::diagnostics::CompileError::PreparationStorage(
                PreparationStorageError::Allocation { .. }
            ))
        ));
        assert_eq!(format!("{:?}", refused.1), before);
        assert_eq!(
            measured.bytes_current,
            i64::try_from(size_of::<(MixedStreamOpenError, MixedTargetAdmission)>()).unwrap()
        );
        // Recovered custody is a usable binding, not merely a matching diagnostic.
        let retry = MixedJoinedStream::open(refused.1, anchor()).unwrap();
        assert!(retry.check_bound_stamp().is_ok());
    }
}

#[test]
fn both_original_input_families_charge_actual_backing_and_two_complete_plan_views() {
    use crate::schedule::exact::{
        AdmittedExactCompiledStream, ExactCompiledPayload, ExactNoteIssuer, ExactPlanEvent,
    };
    for exact in [false, true] {
        let plan = storage_controller_plan();
        let note = plan.resolve_note(crate::ir::NodeId::new(2)).unwrap();
        let binding = if exact {
            let mut issuer = ExactNoteIssuer::new().unwrap();
            let reference = issuer.issue().unwrap();
            let key = MidiNote::new(60).unwrap();
            let events = [
                ExactPlanEvent::new(
                    PlanPosition::ZERO,
                    ExactCompiledPayload::NoteOn {
                        slot: note,
                        key,
                        velocity: Velocity::FULL,
                        note: reference,
                        articulation: crate::articulation::PreparedVoiceArticulation::NONE,
                    },
                ),
                ExactPlanEvent::new(
                    PlanPosition::new(128),
                    ExactCompiledPayload::NoteOff {
                        slot: note,
                        key,
                        note: reference,
                    },
                ),
            ];
            let input = AdmittedExactCompiledStream::admit(&plan, &issuer, &events).unwrap();
            MixedTargetAdmission::admit_exact(plan, input, note).unwrap()
        } else {
            binding(plan, false)
        };
        let plan_view = binding.plan().retained_view_backing_bytes().unwrap();
        let mut copied_input = None;
        let measured = crate::tests::render_allocation::measure_allocations(|| {
            copied_input = Some(binding.stream().clone())
        });
        let mut input_bytes = None;
        assert_eq!(
            crate::tests::render_allocation::count_allocs(|| input_bytes = Some(
                copied_input
                    .as_ref()
                    .unwrap()
                    .retained_backing_bytes()
                    .unwrap()
            )),
            0
        );
        assert_eq!(
            i128::from(measured.bytes_current),
            i128::from(input_bytes.unwrap().get())
        );
        let quote = MixedStreamStorageQuote::for_binding(&binding).unwrap();
        let (control, audio) = MixedStreamControl::open(binding, anchor()).unwrap();
        assert_eq!(Arc::strong_count(&control.plan), 2);
        assert_eq!(
            control.plan.retained_view_backing_bytes().unwrap(),
            plan_view
        );
        assert_eq!(
            control.retained_backing_bytes().unwrap().get()
                + audio.retained_backing_bytes().unwrap().get(),
            quote.retained_backing_bound().get()
        );
        assert!(
            quote.retained_backing_bound().get()
                >= plan_view.get() * 2 + input_bytes.unwrap().get()
        );
    }
}
