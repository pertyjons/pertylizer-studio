use super::*;
use crate::host::input::InputTick;

#[test]
fn a_raw_halt_racing_the_offer_is_source_neutral_until_classified_late() {
    let observation = InputObservation::Frontier {
        tick: InputTick::new(128),
    };
    // Inject the exact post-offer state of an audio self-halt after preflight.
    // No scheduler timing is needed: State and the now-published halt are the
    // observable boundary, while the decisive receipt can still be in flight.
    for decision in [None, Some(MixedRawHaltClass::Terminal)] {
        assert_eq!(
            classify_raw_offer(Err((observation, InputError::State)), true, decision),
            Err(RawOfferRefusal::SelfHalt(observation)),
        );
    }
    assert_eq!(
        classify_raw_offer(
            Err((observation, InputError::State)),
            true,
            Some(MixedRawHaltClass::Late)
        ),
        Ok(None),
    );
    assert_eq!(
        classify_raw_offer(Err((observation, InputError::State)), false, None),
        Err(RawOfferRefusal::Admission(observation, InputError::State)),
    );
}
#[test]
fn the_routing_offer_samples_halt_after_the_capture_can_close() {
    struct ClosingRaw {
        halted: bool,
    }
    impl RawOfferEndpoint for ClosingRaw {
        fn offer(
            &mut self,
            _source: ConnectionGeneration,
            observation: InputObservation,
        ) -> Result<InputEventId, (InputObservation, InputError)> {
            assert!(!self.halted, "raw ran before this offer");
            self.halted = true;
            Err((observation, InputError::State))
        }
        fn halted(&self) -> bool {
            self.halted
        }
    }
    let source = crate::host::issue_capture_source_generation().expect("source");
    let observation = InputObservation::Frontier {
        tick: InputTick::new(128),
    };
    for decision in [
        None,
        Some(MixedRawHaltClass::Terminal),
        Some(MixedRawHaltClass::Late),
    ] {
        let mut raw = ClosingRaw { halted: false };
        let expected = if decision == Some(MixedRawHaltClass::Late) {
            Ok(None)
        } else {
            Err(RawOfferRefusal::SelfHalt(observation))
        };
        assert_eq!(offer_raw(&mut raw, source, observation, decision), expected);
    }
}
