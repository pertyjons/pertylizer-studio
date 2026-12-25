use super::*;
use crate::tests::owned_patch_cases::{capture, fixture, limits, profile, requests};
use perty_engine::{
    host::session::{SessionCommandCapacity, SessionLimits},
    quantities::ChannelLayout,
};
use perty_project::authoring::recording::{
    RuntimeProgramLimit, RuntimeStorage, RuntimeStorageLimits,
};

fn transfers() -> SessionTransferLimits {
    SessionTransferLimits {
        session: SessionLimits {
            commands: SessionCommandCapacity::new(4).unwrap(),
            command_bytes: PreparedBytes::limit(64_000).unwrap(),
        },
        control_bytes: PreparedBytes::limit(1_000_000).unwrap(),
    }
}
fn storage(bytes: u64) -> RuntimeStorage {
    RuntimeStorage::new(RuntimeStorageLimits {
        bytes: RuntimeBytes::new(bytes),
        programs: RuntimeProgramLimit::try_new(3).unwrap(),
    })
}
// Existing owning-session transport behavior is the reference, including its
// initial carry. A raw scheduler that never starts transport has another latency.
fn reference_session(program: &NativeProgram) -> Vec<f32> {
    let (mut control, mut audio) = SessionControl::prepare_exact(
        program.plan().clone().into(),
        program.notes().stream().clone(),
        profile(),
        transfers(),
    )
    .unwrap();
    audio
        .enqueue(control.prepare_play(SampleTime::ZERO).unwrap())
        .unwrap();
    let mut samples = vec![0.0; 512];
    audio
        .render(AudioBlockMut::new(&mut samples, 256, ChannelLayout::Stereo).unwrap())
        .unwrap();
    while let Some(packet) = audio.take_completed() {
        let receipt = control.collect(packet).unwrap();
        assert!(matches!(receipt.outcome, SessionOutcome::Applied { .. }));
    }
    samples
}
fn prepare(program: ManagedNativeProgram, grant: NativeActivationGrant) -> NativeSession {
    let (control, audio) = NativeSession::prepare_pair(&program, &grant).unwrap();
    NativeSession {
        control,
        audio,
        program,
        uncollected: None,
        start_receipt: None,
        reservation: grant.reservation,
    }
}

#[test]
fn native_session_uses_the_same_ledger_and_actual_shared_plan_until_cold_drop() {
    let (data, assets) = fixture();
    let snapshot = capture(data, assets);
    let selected = requests(&snapshot);
    for policy in [MixPolicy::FloatHeadroom, MixPolicy::V1Saturation] {
        let ledger = storage(u64::MAX);
        let program = ManagedNativeProgram::compile(
            &ledger,
            &snapshot,
            &selected,
            profile(),
            limits(),
            policy,
        )
        .unwrap();
        let expected = reference_session(program.outcome().as_ref().unwrap());
        let original_charge = ledger.snapshot().charged;
        let quote = NativeSessionQuote::for_program(&program, profile(), transfers()).unwrap();
        assert_eq!(
            allocation_counter::measure(|| {
                let _ = NativeSessionQuote::for_program(&program, profile(), transfers()).unwrap();
            })
            .count_total,
            0
        );
        let plan_pointer =
            std::sync::Arc::as_ptr(program.outcome().as_ref().unwrap().shared_plan());
        let mut session = None;
        let info = allocation_counter::measure(|| {
            let grant = NativeActivationGrant::reserve(&program, profile(), transfers()).unwrap();
            session = Some(prepare(program, grant));
        });
        assert!(info.bytes_max <= quote.construction.as_u64());
        assert!(u64::try_from(info.bytes_current).unwrap() <= quote.retained.as_u64());
        let mut session = session.unwrap();
        assert!(std::ptr::eq(session.control.plan(), plan_pointer));
        assert_eq!(
            ledger.snapshot().charged.as_u64(),
            original_charge.as_u64() + session.reservation.charged_bytes().as_u64()
        );
        assert!(!session.collect_started().unwrap());
        let mut samples = vec![0.0; 512];
        let info = allocation_counter::measure(|| {
            session
                .render(AudioBlockMut::new(&mut samples, 256, ChannelLayout::Stereo).unwrap())
                .unwrap()
        });
        assert_eq!(info.count_total, 0);
        assert_eq!(info.count_current, 0);
        assert_eq!(info.bytes_current, 0);
        assert!(samples.iter().all(|v| v.is_finite()));
        assert!(samples.iter().any(|v| *v != 0.0));
        assert_eq!(
            samples.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
            expected.iter().map(|v| v.to_bits()).collect::<Vec<_>>()
        );
        assert!(session.collect_started().unwrap());
        assert_eq!(
            session.audio.plan_id(),
            session.program.outcome().as_ref().unwrap().plan().id()
        );
        // Actual native receipt is retained; this is not a canonical confirmation.
        assert!(matches!(
            session.start_receipt.as_ref().unwrap().outcome,
            SessionOutcome::Applied { .. }
        ));
        drop(session);
        assert!(ledger.snapshot().is_empty());
    }
}

#[test]
fn native_session_grant_byte_refusal_precedes_owned_native_construction() {
    let (data, assets) = fixture();
    let snapshot = capture(data, assets);
    let selected = requests(&snapshot);
    let probe = storage(u64::MAX);
    let program = ManagedNativeProgram::compile(
        &probe,
        &snapshot,
        &selected,
        profile(),
        limits(),
        MixPolicy::FloatHeadroom,
    )
    .unwrap();
    let quote = NativeSessionQuote::for_program(&program, profile(), transfers()).unwrap();
    let required = program.charged_bytes().as_u64()
        + quote.construction.as_u64()
        + u64::try_from(size_of::<RuntimeMemoryReservation>()).unwrap();
    drop(program);
    let ledger = storage(required - 1);
    let program = ManagedNativeProgram::compile(
        &ledger,
        &snapshot,
        &selected,
        profile(),
        limits(),
        MixPolicy::FloatHeadroom,
    )
    .unwrap();
    let before = ledger.snapshot();
    let pointers = std::sync::Arc::strong_count(program.outcome().as_ref().unwrap().shared_plan());
    let info = allocation_counter::measure(|| {
        assert!(matches!(
            NativeActivationGrant::reserve(&program, profile(), transfers()),
            Err(NativePreparationError::Storage(
                RuntimeStorageError::Bytes { .. }
            ))
        ));
    });
    assert_eq!(info.count_total, 0);
    assert_eq!(ledger.snapshot(), before);
    assert_eq!(
        std::sync::Arc::strong_count(program.outcome().as_ref().unwrap().shared_plan()),
        pointers
    );
    drop(program);
    assert!(ledger.snapshot().is_empty());
}

#[test]
fn native_session_foreign_grant_returns_both_original_owners_without_preparation() {
    let (data, assets) = fixture();
    let snapshot = capture(data, assets);
    let selected = requests(&snapshot);
    let first = storage(u64::MAX);
    let second = storage(u64::MAX);
    let a = ManagedNativeProgram::compile(
        &first,
        &snapshot,
        &selected,
        profile(),
        limits(),
        MixPolicy::FloatHeadroom,
    )
    .unwrap();
    let b = ManagedNativeProgram::compile(
        &second,
        &snapshot,
        &selected,
        profile(),
        limits(),
        MixPolicy::FloatHeadroom,
    )
    .unwrap();
    let grant = NativeActivationGrant::reserve(&a, profile(), transfers()).unwrap();
    let first_before = first.snapshot();
    let second_before = second.snapshot();
    let mut refusal = None;
    assert_eq!(
        allocation_counter::measure(|| {
            refusal = Some(NativeSession::prepare_pair(&b, &grant).err().unwrap());
        })
        .count_total,
        0
    );
    let refusal = refusal.unwrap();
    assert!(matches!(refusal, NativePreparationError::ForeignGrant));
    assert_eq!(b.charged_bytes(), second_before.charged);
    assert!(grant.reservation.charged_bytes().as_u64() > 0);
    assert_eq!(first.snapshot(), first_before);
    assert_eq!(second.snapshot(), second_before);
    drop(b);
    drop(grant);
    assert!(second.snapshot().is_empty());
    drop(a);
    assert!(first.snapshot().is_empty());
}
