//! Frozen pre-bounded placement, test-only semantic oracle.
use super::*;
impl MixedCompiledInput {
    pub(crate) fn place_original(
        &self,
        anchor: StreamAnchor,
    ) -> Result<Vec<PlacedInputEvent>, SchedulePrepareError> {
        self.events()
            .iter()
            .enumerate()
            .map(|(event_index, event)| {
                let time = match anchor.locate(event.position()) {
                    Located::At(time) => time,
                    Located::BeforeAnchor => {
                        return Err(SchedulePrepareError::BeforeAnchor {
                            event_index,
                            position: event.position(),
                            anchor: anchor.position(),
                        });
                    }
                    Located::Unrepresentable => {
                        return Err(SchedulePrepareError::TimeUnrepresentable {
                            event_index,
                            position: event.position(),
                        });
                    }
                };
                Ok(PlacedInputEvent::new(time, event.payload()))
            })
            .collect()
    }
}
