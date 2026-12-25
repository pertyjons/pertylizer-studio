use super::*;
use crate::tests::owned_patch_cases::{
    capture, effect_storage_fixture, fixture, limits, modulation_storage_fixture, profile, render,
    requests,
};
use perty_engine::ir::IrStorageShape;
fn snapshots() -> Vec<ProjectSnapshot> {
    let (data, assets) = fixture();
    let (mut four, other_assets) = fixture();
    four.instruments[0].performance.max_voices =
        serde_json::from_value(serde_json::json!(4)).unwrap();
    vec![
        capture(data, assets),
        capture(four, other_assets),
        modulation_storage_fixture(),
        effect_storage_fixture(),
    ]
}

#[test]
fn core_price_is_allocation_free_before_native_ir_and_parent_lowerer_keeps_positive_finite_audio() {
    for snapshot in snapshots() {
        let selected = requests(&snapshot);
        for policy in [MixPolicy::FloatHeadroom, MixPolicy::V1Saturation] {
            let mut quote = None;
            assert_eq!(
                allocation_counter::measure(|| quote = Some(
                    NativeProgram::core_storage_quote(&snapshot, &selected, limits(), policy)
                        .unwrap()
                ))
                .count_total,
                0
            );
            let quote = quote.unwrap();
            assert_eq!(quote.shape().ir().scripts.get(), 0);
            assert!(
                quote.construction_backing_bound().get() >= quote.retained_backing_bound().get()
            );
            let (new, entries) = hooks::with(None, false, || {
                sources::compile(
                    &snapshot,
                    &selected,
                    profile(),
                    limits(),
                    policy,
                    VoiceOwnership::Exclusive,
                )
                .unwrap()
            });
            assert_eq!(entries, 1);
            let (old, entries) = hooks::with(None, true, || {
                sources::compile(
                    &snapshot,
                    &selected,
                    profile(),
                    limits(),
                    policy,
                    VoiceOwnership::Exclusive,
                )
                .unwrap()
            });
            assert_eq!(entries, 0);
            source_storage::tests::compare(&new, &old);
            let a = render(&new, 512);
            let b = render(&old, 512);
            assert!(a.iter().all(|s| s.is_finite()));
            assert!(b.iter().all(|s| s.is_finite()));
            assert!(a.iter().any(|s| *s != 0.0));
            assert_eq!(
                a.iter().map(|s| s.to_bits()).collect::<Vec<_>>(),
                b.iter().map(|s| s.to_bits()).collect::<Vec<_>>()
            );
        }
    }
}
#[test]
fn an_underpriced_native_shape_is_retained_as_typed_refusal_before_core_entry() {
    let (data, assets) = fixture();
    let snapshot = capture(data, assets);
    let selected = requests(&snapshot);
    let too_small = NativeCompilationStorageShape::new(
        IrStorageShape::default(),
        VoiceCount::measured(1),
        PreparationEntries::new(0),
        PreparationEntries::new(0),
        NativeSamplerStorageShape::new(PreparationEntries::new(0), SamplerZoneCount::measured(0)),
    );
    let actual = allocation_counter::measure(|| {
        let (result, entries) = hooks::with(Some(too_small), false, || {
            sources::compile(
                &snapshot,
                &selected,
                profile(),
                limits(),
                MixPolicy::FloatHeadroom,
                VoiceOwnership::Exclusive,
            )
        });
        assert_eq!(entries, 0);
        assert!(matches!(
            result,
            Err(Fault::CoreStorage(
                perty_engine::compile::storage::CompilationStorageError::Preparation(
                    perty_engine::compile::storage::PreparationStorageError::Capacity {
                        role: "native Core nodes",
                        ..
                    }
                )
            ))
        ));
    });
    assert_eq!(actual.bytes_current, 0);
    let (new, entries) = hooks::with(None, false, || {
        sources::compile(
            &snapshot,
            &selected,
            profile(),
            limits(),
            MixPolicy::FloatHeadroom,
            VoiceOwnership::Exclusive,
        )
        .unwrap()
    });
    assert_eq!(entries, 1);
    assert!(render(&new, 512).iter().any(|s| *s != 0.0));
}
#[cfg(feature = "mixed-source-rehearsal")]
#[test]
fn mixed_pre_ir_core_price_and_parent_compiler_keep_voice_partition_and_late_split_refusal() {
    let (data, assets) = fixture();
    let snapshot = capture(data, assets);
    let selected = requests(&snapshot);
    let split =
        MixedVoiceSplit::new(HeldNoteCount::measured(1), HeldNoteCount::measured(1)).unwrap();
    for policy in [MixPolicy::FloatHeadroom, MixPolicy::V1Saturation] {
        let mut quote = None;
        assert_eq!(
            allocation_counter::measure(|| quote = Some(
                NativeProgram::mixed_core_storage_quote(
                    &snapshot,
                    &selected,
                    limits(),
                    policy,
                    split
                )
                .unwrap()
            ))
            .count_total,
            0
        );
        assert!(quote.unwrap().retained_backing_bound().get() > 0);
        let (new, entries) = hooks::with(None, false, || {
            sources::compile(
                &snapshot,
                &selected,
                profile(),
                limits(),
                policy,
                VoiceOwnership::Mixed(split),
            )
            .unwrap()
        });
        assert_eq!(entries, 1);
        let (old, _) = hooks::with(None, true, || {
            sources::compile(
                &snapshot,
                &selected,
                profile(),
                limits(),
                policy,
                VoiceOwnership::Mixed(split),
            )
            .unwrap()
        });
        source_storage::tests::compare(&new, &old);
        let a = render(&new, 512);
        let b = render(&old, 512);
        assert!(a.iter().all(|s| s.is_finite()));
        assert!(b.iter().all(|s| s.is_finite()));
        assert!(a.iter().any(|s| *s != 0.0));
        assert_eq!(a, b);
    }
    let invalid =
        MixedVoiceSplit::new(HeldNoteCount::measured(2), HeldNoteCount::measured(1)).unwrap();
    assert!(
        NativeProgram::mixed_core_storage_quote(
            &snapshot,
            &selected,
            limits(),
            MixPolicy::FloatHeadroom,
            invalid
        )
        .is_ok()
    );
    let (new, entries) = hooks::with(None, false, || {
        sources::compile(
            &snapshot,
            &selected,
            profile(),
            limits(),
            MixPolicy::FloatHeadroom,
            VoiceOwnership::Mixed(invalid),
        )
        .unwrap_err()
    });
    assert_eq!(entries, 0);
    let (old, _) = hooks::with(None, true, || {
        sources::compile(
            &snapshot,
            &selected,
            profile(),
            limits(),
            MixPolicy::FloatHeadroom,
            VoiceOwnership::Mixed(invalid),
        )
        .unwrap_err()
    });
    assert_eq!(new.to_string(), old.to_string());
}
