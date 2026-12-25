use super::*;

fn rate(hz: f32) -> SampleRate {
    SampleRate::new(hz).expect("test rate is valid")
}

/// `ScriptLimits::new` with the failure unwrapped, for the same reason.
#[allow(
    clippy::too_many_arguments,
    reason = "one argument per per-program script capacity, as the constructor has"
)]
fn build_script(
    instructions: InstructionCount,
    sources: SlotCount,
    state: SlotCount,
    locals: SlotCount,
    stack: SlotCount,
    arrays: SlotCount,
    elements: SlotCount,
    emits: SlotCount,
    matrix: SlotCount,
    host: SlotCount,
) -> ScriptLimits {
    ScriptLimits::new(
        instructions,
        sources,
        state,
        locals,
        stack,
        arrays,
        elements,
        emits,
        matrix,
        host,
    )
    .expect("valid script limits")
}

/// `EventLimits::new` with the failure unwrapped, for a test that is not about it.
/// A share partition that fits any cap of six or more.
///
/// Six positive shares cannot fit a cap below six, which is a real consequence of
/// ADR-0046 clause 1 rather than a test convenience: a profile whose per-quantum cap
/// is smaller than the number of producer classes cannot represent the partition at
/// all.
fn minimal_shares() -> ProducerShares {
    let one = EventCount::limit(1).expect("positive");
    ProducerShares::new(one, one, one, one, one, one, one).expect("a valid minimal partition")
}

fn build_events(
    per_quantum: EventCount,
    expansion: EventCount,
    in_flight: EventCount,
    horizon: FrameCount,
    command: EventCount,
    egress: EventCount,
) -> EventLimits {
    EventLimits::new(
        per_quantum,
        expansion,
        in_flight,
        horizon,
        QueueCapacities::new(EventCount::limit(1).expect("positive"), command, egress)
            .expect("valid queue depths"),
        minimal_shares(),
    )
    .expect("valid event limits")
}

/// Shares that sum to `cap`, with the release share and hold capacity given.
fn shares_summing_to(
    compiled: u32,
    release: u32,
    hold: u32,
) -> Result<ProducerShares, ProfileError> {
    ProducerShares::new(
        EventCount::limit(compiled)?,
        EventCount::limit(1)?,
        EventCount::limit(1)?,
        EventCount::limit(1)?,
        EventCount::limit(1)?,
        EventCount::limit(release)?,
        EventCount::limit(hold)?,
    )
}

#[test]
fn a_release_share_one_below_the_hold_capacity_is_refused_and_equality_is_accepted() {
    // The exit gate names this pair explicitly. ADR-0046 clause 1 requires every
    // outstanding non-compiled hold to be able to redeem an individual release into
    // one destination quantum, so a release share below the hold capacity admits an
    // obligation it cannot discharge. The boundary is the whole content of the rule:
    // a test that only checked a far-below value would pass against `>` as well as
    // `>=`, and the two differ exactly at equality.
    match shares_summing_to(1, 39, 40) {
        Err(ProfileError::ReleaseShareBelowHoldCapacity { share, capacity }) => {
            assert_eq!(share.get(), 39);
            assert_eq!(capacity.get(), 40, "the refusal names both fields");
        }
        other => panic!("expected a release-share refusal naming both fields, got {other:?}"),
    }

    assert!(
        shares_summing_to(1, 40, 40).is_ok(),
        "equality is admitted: one release per outstanding hold is exactly enough"
    );
    assert!(
        shares_summing_to(1, 41, 40).is_ok(),
        "a larger release share is admitted while it still fits the sum"
    );
}

#[test]
fn a_zero_release_hold_capacity_is_refused_by_name() {
    // `release_hold_capacity` is a positive capacity, not a conversion from
    // `HeldNoteCount` and not the zero-valued measurement `EventCount::NONE`. The
    // group constructor takes already-built newtypes, so a caller can hand it a
    // `NONE` and bypass `limit`'s own check; this is where that hole is closed.
    let one = EventCount::limit(1).expect("positive");
    match ProducerShares::new(one, one, one, one, one, one, EventCount::NONE) {
        Err(ProfileError::Quantity(QuantityError::ZeroCapacity { quantity })) => {
            assert_eq!(quantity, "release_hold_capacity");
        }
        other => panic!("expected a zero-capacity refusal naming the field, got {other:?}"),
    }
}

#[test]
fn every_share_refuses_zero_under_its_own_name() {
    // One case per share, so a share added to the group without its guard fails
    // here rather than silently admitting a class that can hold nothing.
    let one = EventCount::limit(1).expect("positive");
    let names = [
        "compiled_event_share",
        "authored_runtime_event_share",
        "live_event_share",
        "session_event_share",
        "internal_event_share",
        "release_event_share",
        "release_hold_capacity",
    ];
    for (index, expected) in names.into_iter().enumerate() {
        let mut values = [one; 7];
        values[index] = EventCount::NONE;
        let built = ProducerShares::new(
            values[0], values[1], values[2], values[3], values[4], values[5], values[6],
        );
        match built {
            Err(ProfileError::Quantity(QuantityError::ZeroCapacity { quantity })) => {
                assert_eq!(
                    quantity, expected,
                    "the refusal names the field that was zero"
                );
            }
            other => panic!("expected {expected} to refuse zero, got {other:?}"),
        }
    }
}

#[test]
fn the_share_sum_may_equal_the_cap_but_not_exceed_it() {
    // ADR-0046 clause 1: any difference between the sum and the cap is unusable
    // safety slack, so equality is legal and carries no slack at all. A sum *above*
    // the cap is the failure, because six individually conforming producers could
    // then jointly overfill one quantum — the joint peak the partition exists to
    // make safe.
    let horizon = FrameCount::new(4_096);
    let one = EventCount::limit(1).expect("positive");
    let build = |cap: u32, shares: ProducerShares| {
        EventLimits::new(
            EventCount::limit(cap).expect("positive"),
            one,
            one,
            horizon,
            QueueCapacities::new(one, one, one).expect("valid queue depths"),
            shares,
        )
    };

    let exact = shares_summing_to(1, 1, 1).expect("a valid partition");
    assert_eq!(exact.share_sum(), EventCount::limit(6).ok());
    assert!(
        build(6, exact).is_ok(),
        "a sum equal to the cap is admitted"
    );

    match build(5, exact) {
        Err(ProfileError::ProducerSharesExceedQuantumCap { sum, cap }) => {
            assert_eq!(sum.get(), 6);
            assert_eq!(cap.get(), 5, "the refusal names both the sum and the cap");
        }
        other => panic!("expected a share-sum refusal naming both, got {other:?}"),
    }
}

#[test]
fn no_profile_can_carry_a_per_quantum_cap_below_the_number_of_producer_classes() {
    // A consequence of the partition rather than a separate rule, and worth its own
    // check because it is the one that changes what profiles exist: six positive
    // shares cannot fit five events, so five is now unrepresentable. Anything that
    // wants a smaller cap wants a different partition, which is a specification
    // change.
    let one = EventCount::limit(1).expect("positive");
    let shares = ProducerShares::new(one, one, one, one, one, one, one).expect("valid");
    for cap in 1..=5 {
        assert!(
            EventLimits::new(
                EventCount::limit(cap).expect("positive"),
                one,
                one,
                FrameCount::new(4_096),
                QueueCapacities::new(one, one, one).expect("valid queue depths"),
                shares,
            )
            .is_err(),
            "a cap of {cap} cannot carry six positive shares"
        );
    }
}

#[test]
fn the_live_share_must_cover_the_whole_ingress_queue_not_a_typical_occupancy() {
    // ADR-0046 clause 3's live-share lower bound, at its boundary. The bound is the
    // queue's whole depth: the record's failure-mode audit enumerates "every accepted
    // ingress event is late and converges on one boundary", and its producer table
    // says an accepted entry waits only for its destination — never for publication
    // capacity — so a share covering less would have to hold one back.
    let horizon = FrameCount::new(4_096);
    let one = EventCount::limit(1).expect("positive");
    let build = |live: u32, ingress: u32| {
        let shares = ProducerShares::new(
            one,
            one,
            EventCount::limit(live).expect("positive"),
            one,
            one,
            one,
            one,
        )
        .expect("a valid partition");
        EventLimits::new(
            EventCount::limit(64).expect("positive"),
            one,
            one,
            horizon,
            QueueCapacities::new(EventCount::limit(ingress).expect("positive"), one, one)
                .expect("valid queue depths"),
            shares,
        )
    };

    match build(7, 8) {
        Err(ProfileError::LiveShareBelowIngressCapacity { share, capacity }) => {
            assert_eq!(share.get(), 7);
            assert_eq!(capacity.get(), 8, "the refusal names both fields");
        }
        other => panic!("expected a live-share refusal naming both fields, got {other:?}"),
    }

    assert!(
        build(8, 8).is_ok(),
        "equality is admitted: the share covers exactly one full snapshot"
    );
    assert!(
        build(9, 8).is_ok(),
        "a larger share is admitted while it still fits the sum"
    );
}

#[test]
fn every_queue_depth_refuses_zero_under_its_own_name() {
    // A queue that admits nothing is not a bounded queue, it is an absent one, and a
    // profile carrying one would report input refused against a budget of nothing. One
    // case per depth, so a queue added to the group without its guard fails here.
    let one = EventCount::limit(1).expect("positive");
    let names = [
        "performance_ingress_capacity",
        "command_queue_capacity",
        "event_egress_capacity",
    ];
    for (index, expected) in names.into_iter().enumerate() {
        let mut values = [one; 3];
        values[index] = EventCount::NONE;
        match QueueCapacities::new(values[0], values[1], values[2]) {
            Err(ProfileError::Quantity(QuantityError::ZeroCapacity { quantity })) => {
                assert_eq!(
                    quantity, expected,
                    "the refusal names the field that was zero"
                );
            }
            other => panic!("expected {expected} to refuse zero, got {other:?}"),
        }
    }
}

#[test]
fn the_quanta_per_callback_is_derived_and_rounds_up() {
    // ADR-0046 clause 1 requires a derived `QuantumCount` rather than a raw count.
    // The block below `Q` is the case a floor division would get wrong: it renders
    // one quantum, not zero, and a zero here would make every relation built on it
    // vacuous.
    for (block, expected) in [
        (1_u64, 1_u32),
        (63, 1),
        (64, 1),
        (65, 2),
        (256, 4),
        (4_096, 64),
    ] {
        let capabilities = HostCapabilities::harness(
            rate(48_000.0),
            FrameCount::new(block),
            ChannelLayout::Stereo,
        )
        .expect("valid capabilities");
        let quanta = capabilities
            .max_quanta_per_callback()
            .expect("a device block size fits a QuantumCount");
        assert_eq!(
            quanta.get(),
            expected,
            "{block} frames covers {expected} quanta"
        );
    }
}

#[test]
fn the_scheduled_window_must_cover_the_compiled_floor_exactly_at_the_boundary() {
    // ADR-0046 clause 1: one callback's worth of compiled entitlement must always be
    // publishable. The boundary is where the rule lives — one below the product is
    // refused and the product itself is admitted — so a `>` written for a `>=` fails
    // here.
    let capabilities =
        HostCapabilities::harness(rate(48_000.0), FrameCount::new(256), ChannelLayout::Stereo)
            .expect("valid capabilities");
    let quanta = capabilities.max_quanta_per_callback().expect("fits");
    assert_eq!(quanta.get(), 4);

    let defaults = RenderLimits::engine_defaults(capabilities).expect("defaults are valid");
    let shares = defaults.events().shares();
    let floor = shares
        .compiled_event_share()
        .checked_over(quanta)
        .expect("the floor is representable");
    let at_floor = floor.get();

    let with_window = |window: u32| {
        let events = EventLimits::new(
            defaults.events().max_events_per_quantum(),
            defaults.events().max_note_expansion_per_tick(),
            EventCount::limit(window).expect("positive"),
            defaults.events().forward_event_horizon(),
            defaults.events().queues(),
            shares,
        )
        .expect("only the window changed");
        let limits = RenderLimits::new(
            defaults.stream(),
            defaults.graph(),
            defaults.voices(),
            events,
            defaults.observation(),
            defaults.mixing(),
            defaults.memory(),
            defaults.script(),
            defaults.recording(),
            defaults.cost(),
        )
        .expect("only the window changed");
        HostProfile::new(capabilities, limits)
    };

    match with_window(at_floor - 1) {
        Err(ProfileError::ScheduledWindowBelowCompiledFloor {
            in_flight,
            floor: named,
            share,
            quanta: named_quanta,
        }) => {
            assert_eq!(in_flight.get(), at_floor - 1);
            assert_eq!(named, floor);
            assert_eq!(share, shares.compiled_event_share());
            assert_eq!(named_quanta.get(), 4, "the refusal names every term");
        }
        other => panic!("expected a compiled-floor refusal naming every term, got {other:?}"),
    }
    assert!(
        with_window(at_floor).is_ok(),
        "the product itself is exactly enough"
    );
}

#[test]
fn a_window_that_overflows_is_reported_as_the_window_and_not_as_the_block() {
    // ADR-0046 clause 1 requires every multiplication and conversion to be checked,
    // and a checked failure is only useful if it names the right cause. These two
    // overflow for different reasons and must not be reported as one: at a compiled
    // share of 96, this block's 44,739,200 quanta fit a `QuantumCount` while the
    // window they imply is exactly 2^32 and does not fit an `EventCount`. An earlier
    // revision reported both as a block-size failure, which the independent review
    // found by constructing exactly this witness.
    let block = FrameCount::new(2_863_308_737);
    let capabilities = HostCapabilities::harness(rate(48_000.0), block, ChannelLayout::Stereo)
        .expect("valid capabilities");

    assert_eq!(
        capabilities
            .max_quanta_per_callback()
            .expect("the quanta themselves fit")
            .get(),
        44_739_200,
        "the premise: this block's quanta are representable, so the window is what fails"
    );

    match RenderLimits::engine_defaults(capabilities) {
        Err(ProfileError::EventTotalUnrepresentable { total }) => {
            assert_eq!(total, "the default max_scheduled_events_in_flight");
        }
        other => panic!("expected the window to be named as the cause, got {other:?}"),
    }
}

#[test]
fn a_sealed_batch_extent_that_cannot_be_named_is_refused_as_the_batch() {
    // Not the sealed-store *coverage* relation, which binds the publication arbiter's
    // store rather than the profile: this is the checked-arithmetic obligation over the
    // same extent. A profile whose extent no `EventCount` can name describes a batch no
    // allocation could satisfy, so it is refused here rather than at the preparation
    // that would try. The block is chosen so that every other relation passes and only
    // this one fails: 20,000,000 quanta against a
    // compiled share of 96 give a window of 1.92e9, which fits, while the same quanta
    // against the 256-event cap give a sealed-batch extent of 5.12e9, which does not.
    // Without the check, that profile would build and the failure would surface in
    // the phase that tries to allocate the batch.
    let block = FrameCount::new(20_000_000 * u64::from(QUANTUM_FRAMES));
    let capabilities = HostCapabilities::harness(rate(48_000.0), block, ChannelLayout::Stereo)
        .expect("valid capabilities");
    let limits = RenderLimits::engine_defaults(capabilities)
        .expect("the window itself is representable at this block size");

    match HostProfile::new(capabilities, limits) {
        Err(ProfileError::EventTotalUnrepresentable { total }) => {
            assert_eq!(total, "the sealed-batch extent for one callback");
        }
        other => panic!("expected the sealed batch to be named as the cause, got {other:?}"),
    }
}

#[test]
fn the_default_partition_satisfies_every_relation_at_every_admissible_block_size() {
    // The companion to the horizon's own coverage test, and for the same reason: the
    // compiled floor scales with the block size, so a default that fits one device
    // can fail another. The 1,000,000-frame block is implausible as a device and is
    // exactly why testing rather than reasoning is what catches it.
    for block in [1_u64, 63, 64, 65, 1_024, 4_096, 48_000, 96_000, 1_000_000] {
        let capabilities = HostCapabilities::harness(
            rate(48_000.0),
            FrameCount::new(block),
            ChannelLayout::Stereo,
        )
        .expect("valid capabilities");
        let limits = RenderLimits::engine_defaults(capabilities)
            .unwrap_or_else(|error| panic!("defaults must build at {block} frames: {error:?}"));
        let shares = limits.events().shares();

        assert!(
            shares
                .share_sum()
                .is_some_and(|sum| sum <= limits.events().max_events_per_quantum()),
            "the default partition must fit the default cap"
        );
        assert!(
            shares.release_event_share() >= shares.release_hold_capacity(),
            "the default release share must cover its hold capacity"
        );
        assert!(
            shares.live_event_share() >= limits.events().queues().performance_ingress_capacity(),
            "the default live share must cover the default ingress queue"
        );
        assert!(
            HostProfile::new(capabilities, limits).is_ok(),
            "a {block}-frame maximum block must produce a valid default profile"
        );
    }
}

fn harness_profile() -> HostProfile {
    HostProfile::harness(
        rate(48_000.0),
        FrameCount::new(1_024),
        ChannelLayout::Stereo,
    )
    .expect("the default harness profile is valid")
}

#[test]
fn the_default_profile_is_valid() {
    let profile = harness_profile();
    assert_eq!(
        profile.capabilities().source(),
        CapabilitySource::Harness,
        "the harness path must not claim to have queried a device"
    );
}

#[test]
fn a_rate_outside_the_accepted_range_fails_construction_naming_both_fields() {
    // Below the range.
    let low = HostCapabilities::harness(rate(4_000.0), FrameCount::new(512), ChannelLayout::Stereo)
        .expect("capabilities alone do not check the range");
    let limits = RenderLimits::engine_defaults(low).expect("defaults are valid");
    match HostProfile::new(low, limits) {
        Err(ProfileError::SampleRateOutsideAcceptedRange { rate, range }) => {
            assert_eq!(rate.as_f32(), 4_000.0);
            assert_eq!(range.minimum().as_f32(), SampleRateRange::MINIMUM_HZ);
        }
        other => panic!("expected a range refusal naming both fields, got {other:?}"),
    }
}

#[test]
fn a_rate_above_the_accepted_range_also_fails() {
    let high =
        HostCapabilities::harness(rate(200_000.0), FrameCount::new(512), ChannelLayout::Stereo)
            .expect("capabilities alone do not check the range");
    let limits = RenderLimits::engine_defaults(high).expect("defaults are valid");
    assert!(matches!(
        HostProfile::new(high, limits),
        Err(ProfileError::SampleRateOutsideAcceptedRange { .. })
    ));
}

#[test]
fn both_endpoints_of_the_accepted_range_are_admissible() {
    for hz in [
        SampleRateRange::MINIMUM_HZ,
        crate::quantities::DeviceSampleRate::MAX_SUPPORTED.as_f32(),
    ] {
        let capabilities =
            HostCapabilities::harness(rate(hz), FrameCount::new(512), ChannelLayout::Stereo)
                .expect("valid capabilities");
        let limits = RenderLimits::engine_defaults(capabilities).expect("defaults are valid");
        assert!(
            HostProfile::new(capabilities, limits).is_ok(),
            "{hz} Hz is an inclusive endpoint and must be admissible"
        );
    }
}

#[test]
fn a_horizon_below_the_block_plus_quantum_floor_fails_naming_both_fields() {
    let capabilities = HostCapabilities::harness(
        rate(48_000.0),
        FrameCount::new(1_024),
        ChannelLayout::Stereo,
    )
    .expect("valid capabilities");
    let defaults = RenderLimits::engine_defaults(capabilities).expect("defaults are valid");
    let events = build_events(
        defaults.events().max_events_per_quantum(),
        defaults.events().max_note_expansion_per_tick(),
        defaults.events().max_scheduled_events_in_flight(),
        // One frame below the floor.
        FrameCount::new(1_024 + u64::from(QUANTUM_FRAMES) - 1),
        defaults.events().queues().command_queue_capacity(),
        defaults.events().queues().event_egress_capacity(),
    );
    let limits = RenderLimits::new(
        defaults.stream(),
        defaults.graph(),
        defaults.voices(),
        events,
        defaults.observation(),
        defaults.mixing(),
        defaults.memory(),
        defaults.script(),
        defaults.recording(),
        defaults.cost(),
    )
    .expect("only the profile checks the horizon floor");

    match HostProfile::new(capabilities, limits) {
        Err(ProfileError::ForwardHorizonBelowFloor {
            horizon,
            block,
            quantum,
        }) => {
            assert_eq!(horizon.as_u64(), 1_024 + u64::from(QUANTUM_FRAMES) - 1);
            assert_eq!(block.as_u64(), 1_024);
            assert_eq!(quantum, QUANTUM_FRAMES);
        }
        other => panic!("expected a horizon refusal naming both fields, got {other:?}"),
    }
}

#[test]
fn the_default_horizon_clears_its_floor_at_every_admissible_block_size() {
    // Including a block above one second's worth of frames, which is the case
    // a flat one-second default failed. The device is implausible, which is
    // exactly why testing would not have found it.
    for block in [1_u64, 64, 63, 1_024, 4_096, 48_000, 96_000, 1_000_000] {
        let capabilities = HostCapabilities::harness(
            rate(48_000.0),
            FrameCount::new(block),
            ChannelLayout::Stereo,
        )
        .expect("valid capabilities");
        let limits = RenderLimits::engine_defaults(capabilities).expect("defaults are valid");
        assert!(
            HostProfile::new(capabilities, limits).is_ok(),
            "a {block}-frame maximum block must produce a valid default profile"
        );
    }
}

#[test]
fn a_block_size_below_one_quantum_is_admitted() {
    // `HOST-INV-012`: ADR-0001 clause 6 primes the output carry with `Q`
    // frames of silence precisely so that any callback size works, so a
    // `maximum_block_size >= Q` clause would refuse a host the render model
    // was built for.
    let profile = HostProfile::harness(rate(48_000.0), FrameCount::new(1), ChannelLayout::Mono);
    assert!(profile.is_ok());
}

#[test]
fn a_zero_frame_maximum_block_is_refused() {
    assert!(matches!(
        HostCapabilities::harness(rate(48_000.0), FrameCount::ZERO, ChannelLayout::Mono),
        Err(ProfileError::Quantity(QuantityError::ZeroCapacity { .. }))
    ));
}

#[test]
fn script_host_slots_below_mod_matrix_slots_fail_naming_both() {
    let capabilities =
        HostCapabilities::harness(rate(48_000.0), FrameCount::new(512), ChannelLayout::Stereo)
            .expect("valid capabilities");
    let defaults = RenderLimits::engine_defaults(capabilities).expect("defaults are valid");
    let script = build_script(
        defaults.script().max_instructions_per_program(),
        defaults.script().max_sources_per_program(),
        defaults.script().max_state_slots_per_program(),
        defaults.script().max_locals_per_program(),
        defaults.script().max_eval_stack_depth(),
        defaults.script().max_arrays_per_program(),
        defaults.script().max_array_elements(),
        defaults.script().max_emits_per_program(),
        SlotCount::limit(16).expect("valid slot count"),
        SlotCount::limit(8).expect("valid slot count"),
    );
    let built = RenderLimits::new(
        defaults.stream(),
        defaults.graph(),
        defaults.voices(),
        defaults.events(),
        defaults.observation(),
        defaults.mixing(),
        defaults.memory(),
        script,
        defaults.recording(),
        defaults.cost(),
    );
    match built {
        Err(ProfileError::ScriptHostSlotsBelowModMatrix { host, matrix }) => {
            assert_eq!(host.get(), 8);
            assert_eq!(matrix.get(), 16);
        }
        other => panic!("expected a slot-floor refusal naming both fields, got {other:?}"),
    }
}

#[test]
fn raising_the_host_slots_alone_is_accepted() {
    // V1's assertion is an inequality, and this is the case the single-field
    // model forbade: the script host is module-agnostic, so more host slots
    // than matrix slots is legal.
    let capabilities =
        HostCapabilities::harness(rate(48_000.0), FrameCount::new(512), ChannelLayout::Stereo)
            .expect("valid capabilities");
    let defaults = RenderLimits::engine_defaults(capabilities).expect("defaults are valid");
    let script = build_script(
        defaults.script().max_instructions_per_program(),
        defaults.script().max_sources_per_program(),
        defaults.script().max_state_slots_per_program(),
        defaults.script().max_locals_per_program(),
        defaults.script().max_eval_stack_depth(),
        defaults.script().max_arrays_per_program(),
        defaults.script().max_array_elements(),
        defaults.script().max_emits_per_program(),
        SlotCount::limit(16).expect("valid slot count"),
        SlotCount::limit(64).expect("valid slot count"),
    );
    assert!(
        RenderLimits::new(
            defaults.stream(),
            defaults.graph(),
            defaults.voices(),
            defaults.events(),
            defaults.observation(),
            defaults.mixing(),
            defaults.memory(),
            script,
            defaults.recording(),
            defaults.cost(),
        )
        .is_ok()
    );
}

#[test]
fn a_zero_capacity_is_refused_by_the_group_constructor_and_named_by_field() {
    // The group constructors take already-built newtypes, so `measured(0)` and `NONE`
    // could bypass `limit`'s own zero check and reach admission — where a plan would
    // be refused against a budget of nothing. The diagnostic names the *field*, which
    // is what a reader has to change, rather than the type.
    let error = GraphLimits::new(
        NodeCount::NONE,
        EdgeCount::limit(1).expect("positive"),
        FanOut::limit(1).expect("positive"),
        NodeCount::limit(1).expect("positive"),
        NodeCount::limit(1).expect("positive"),
    );
    match error {
        Err(ProfileError::Quantity(QuantityError::ZeroCapacity { quantity })) => {
            assert_eq!(quantity, "max_nodes");
        }
        other => panic!("expected a zero-capacity refusal naming the field, got {other:?}"),
    }

    // One per group, so a group added without the check fails here.
    assert!(
        EventLimits::new(
            EventCount::NONE,
            EventCount::limit(1).expect("positive"),
            EventCount::limit(1).expect("positive"),
            FrameCount::new(1),
            QueueCapacities::new(
                EventCount::limit(1).expect("positive"),
                EventCount::limit(1).expect("positive"),
                EventCount::limit(1).expect("positive"),
            )
            .expect("valid queue depths"),
            minimal_shares(),
        )
        .is_err()
    );
    assert!(
        ObservationLimits::new(TapCount::NONE, FrameCount::new(1), FrameCount::new(1)).is_err()
    );
    assert!(
        MixingLimits::new(
            MixChannelCount::NONE,
            BusCount::limit(1).expect("positive"),
            SendCount::limit(1).expect("positive"),
        )
        .is_err()
    );
    assert!(
        MemoryLimits::new(
            PreparedBytes::NONE,
            PreparedBytes::limit(1).expect("positive"),
            PreparedBytes::limit(1).expect("positive"),
        )
        .is_err()
    );
    assert!(
        RecordingLimits::new(HeldNoteCount::NONE, EventCount::limit(1).expect("positive")).is_err()
    );
    assert!(build_script_is_err());
    assert!(CostBudget::new(CostRatio::measured(0.0).expect("finite")).is_err());
    assert!(
        VoiceLimits::new(
            VoiceCount::NONE,
            VoiceCount::limit(1).expect("positive"),
            VoiceCount::limit(1).expect("positive"),
            HeldNoteCount::limit(1).expect("positive"),
            FrameCount::new(1),
        )
        .is_err()
    );
}

/// A zero slot count anywhere in the script group is refused.
fn build_script_is_err() -> bool {
    ScriptLimits::new(
        InstructionCount::limit(1).expect("positive"),
        SlotCount::NONE,
        SlotCount::limit(1).expect("positive"),
        SlotCount::limit(1).expect("positive"),
        SlotCount::limit(1).expect("positive"),
        SlotCount::limit(1).expect("positive"),
        SlotCount::limit(1).expect("positive"),
        SlotCount::limit(1).expect("positive"),
        SlotCount::limit(1).expect("positive"),
        SlotCount::limit(1).expect("positive"),
    )
    .is_err()
}

#[test]
fn the_retirement_budget_is_derived_and_cannot_bind() {
    let profile = harness_profile();
    assert_eq!(
        profile.limits().voices().max_concurrent_retiring_voices(),
        profile.limits().voices().max_active_voices(),
        "a plan swap retires whatever is sounding, so this budget must not bind"
    );
}

#[test]
fn an_inverted_voice_range_is_refused() {
    assert!(matches!(
        VoiceLimits::new(
            VoiceCount::limit(128).expect("valid"),
            VoiceCount::limit(1).expect("valid"),
            VoiceCount::limit(512).expect("valid"),
            HeldNoteCount::limit(512).expect("valid"),
            FrameCount::new(128),
        ),
        Err(ProfileError::InvertedVoiceRange { .. })
    ));
}

#[test]
fn held_notes_and_voices_do_not_convert() {
    // `HeldNoteCount` and `VoiceCount` are deliberately unconvertible: a held
    // note is a source obligation and a voice is a resource. Their equal
    // default of 512 is a coincidence of value, not a derivation — nothing
    // here can express "equal to `max_active_voices`", which is what keeps
    // Phase 6 from inheriting a comment instead of a rule.
    let profile = harness_profile();
    assert_eq!(profile.limits().voices().max_held_notes().get(), 512);
    assert_eq!(profile.limits().voices().max_active_voices().get(), 512);
}
