//! Live control changes through the private mixed owner's merger and audio service.
//!
//! The fixture plan binds no controller cell, so these tests check the command's custody
//! where no credit is due: one ordinary command place, no credit reserved even when the
//! budget is exhausted, and a refusal for want of a place that changes nothing. Changes
//! that bind cells, and the budget arm requires for them, are the bridge's tests.

use super::{
    super::super::{
        MixedIngressQueueCount,
        controller::{MixedControllerSubmitError, MixedControllerWrite},
    },
    MixedIngressOutcome, MixedIngressRequest, ORIGIN, armed, collect_all, free_units, outcome_for,
    service_without_allocation, settled_credits,
};
use crate::{controller::MidiCcNumber, quantities::NormalizedValue, time::SampleTime};

fn write(value: f32) -> MixedControllerWrite {
    MixedControllerWrite::received(
        MidiCcNumber::new(74).expect("CC"),
        crate::quantities::MidiChannel::new(3).expect("valid channel"),
        NormalizedValue::new(value).expect("level"),
    )
}

#[test]
fn a_change_no_cell_binds_spends_one_place_and_no_credit() {
    for compiled_first in [true, false] {
        let (mut control, audio) = armed(compiled_first);
        let room = control.ingress_room();
        let free = control.bend_credits_free;
        let ordinary = free_units(&audio);
        let (_, request) = control
            .submit_controller(ORIGIN, SampleTime::new(140), write(0.5))
            .expect("minted");
        assert_eq!(control.ingress_room(), room - 1);
        assert_eq!(
            control.bend_credits_free, free,
            "a credit no cell needs was reserved"
        );
        let audio = service_without_allocation(audio);
        let results = collect_all(&mut control);
        let MixedIngressOutcome::Controller(Ok(applied)) = outcome_for(&results, request) else {
            panic!("the change must be applied: {results:?}");
        };
        // No cell of this plan is bound: nothing is written and every credit returns.
        assert_eq!(applied.written, 0);
        assert_eq!(control.ingress_room(), room);
        assert_eq!(settled_credits(&control, &audio), free.as_usize());
        assert_eq!(free_units(&audio), ordinary, "ordinary room is untouched");
        assert!(matches!(request, MixedIngressRequest::Controller { .. }));
    }
}

#[test]
fn an_unbound_change_never_waits_for_credit_and_a_full_ring_mints_nothing() {
    // An exhausted budget cannot hold back a change that needs none of it.
    let (mut control, _audio) = armed(true);
    let room = control.ingress_room();
    control.bend_credits_free = MixedIngressQueueCount::NONE;
    let (_, request) = control
        .submit_controller(ORIGIN, SampleTime::new(140), write(0.25))
        .expect("an unbound change is minted with no credit");
    assert!(matches!(request, MixedIngressRequest::Controller { .. }));
    assert_eq!(control.ingress_room(), room - 1);
    assert_eq!(control.bend_credits_free, MixedIngressQueueCount::NONE);

    let (mut control, _audio) = armed(true);
    let free = control.bend_credits_free;
    control.ingress_outstanding = control.ingress_capacity;
    assert_eq!(
        control.submit_controller(ORIGIN, SampleTime::new(140), write(0.25)),
        Err(MixedControllerSubmitError::Full)
    );
    assert_eq!(control.bend_credits_free, free);
}
