//! One admitted source family, retained without a second normalized event vector.
use crate::{
    plan::PlanId,
    schedule::{
        AdmittedCompiledStream, PlanEvent, SchedulePrepareError, StampPayload, StampSource,
        exact::{AdmittedExactCompiledStream, ExactPlanEvent},
    },
    stream::crossing::ActivationInput,
    time::{Located, PlanPosition, SampleTime, StreamAnchor},
};

/// The original admitted compiled input bound to a mixed owner.
///
/// Exact references retain their own pairing law until cold tokenization. Recovery
/// returns this same family; neither variant is converted to the other.
#[derive(Debug, Clone, PartialEq)]
#[must_use]
pub enum MixedCompiledInput {
    Keyed(AdmittedCompiledStream),
    Exact(AdmittedExactCompiledStream),
}
impl MixedCompiledInput {
    /// The immutable plan that admitted this source.
    pub const fn plan(&self) -> PlanId {
        match self {
            Self::Keyed(source) => source.plan(),
            Self::Exact(source) => source.plan(),
        }
    }
    /// Actual retained backing of the original input family; no normalized copy.
    pub fn retained_backing_bytes(
        &self,
    ) -> Result<crate::quantities::PreparedBytes, crate::schedule::ScheduleStorageError> {
        match self {
            Self::Keyed(source) => source.retained_backing_bytes(),
            Self::Exact(source) => source.retained_backing_bytes(),
        }
    }
    pub(crate) const fn events(&self) -> InputEvents<'_> {
        InputEvents(self)
    }
    pub(crate) fn place(
        &self,
        anchor: StreamAnchor,
    ) -> Result<Vec<PlacedInputEvent>, SchedulePrepareError> {
        let mut placed =
            crate::schedule::storage::reserve(self.events().len(), "mixed placed input")?;
        for (event_index, event) in self.events().iter().enumerate() {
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
            crate::schedule::storage::push(
                &mut placed,
                PlacedInputEvent::new(time, event.payload()),
                "mixed placed input",
            )?;
        }
        Ok(placed)
    }
    #[cfg(feature = "mixed-transfer-rehearsal")]
    pub(crate) fn owned_heap_bytes(&self) -> Option<crate::quantities::PreparedBytes> {
        match self {
            Self::Keyed(source) => source.owned_heap_bytes(),
            Self::Exact(source) => source.owned_heap_bytes(),
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct InputEvent {
    position: PlanPosition,
    payload: StampPayload,
}
impl InputEvent {
    fn from_event<E: ActivationInput>(event: E) -> Self {
        Self {
            position: event.position(),
            payload: event.addressed(),
        }
    }
    pub(crate) const fn position(self) -> PlanPosition {
        self.position
    }
    pub(crate) const fn payload(self) -> StampPayload {
        self.payload
    }
}

/// Borrowed inspection only; every event comes from the retained admitted vector.
#[derive(Clone, Copy)]
pub(crate) struct InputEvents<'a>(&'a MixedCompiledInput);
impl<'a> InputEvents<'a> {
    pub(crate) fn len(self) -> usize {
        match self.0 {
            MixedCompiledInput::Keyed(s) => s.events().len(),
            MixedCompiledInput::Exact(s) => s.events().len(),
        }
    }
    pub(crate) fn get(self, index: usize) -> Option<InputEvent> {
        match self.0 {
            MixedCompiledInput::Keyed(s) => {
                s.events().get(index).copied().map(InputEvent::from_event)
            }
            MixedCompiledInput::Exact(s) => {
                s.events().get(index).copied().map(InputEvent::from_event)
            }
        }
    }
    pub(crate) fn partition_point(self, mut predicate: impl FnMut(InputEvent) -> bool) -> usize {
        match self.0 {
            MixedCompiledInput::Keyed(s) => s
                .events()
                .partition_point(|event| predicate(InputEvent::from_event(*event))),
            MixedCompiledInput::Exact(s) => s
                .events()
                .partition_point(|event| predicate(InputEvent::from_event(*event))),
        }
    }
    pub(crate) fn iter(self) -> InputIter<'a> {
        match self.0 {
            MixedCompiledInput::Keyed(s) => InputIter::Keyed(s.events().iter()),
            MixedCompiledInput::Exact(s) => InputIter::Exact(s.events().iter()),
        }
    }
}
pub(crate) enum InputIter<'a> {
    Keyed(std::slice::Iter<'a, PlanEvent>),
    Exact(std::slice::Iter<'a, ExactPlanEvent>),
}
impl Iterator for InputIter<'_> {
    type Item = InputEvent;
    fn next(&mut self) -> Option<Self::Item> {
        match self {
            Self::Keyed(events) => events.next().copied().map(InputEvent::from_event),
            Self::Exact(events) => events.next().copied().map(InputEvent::from_event),
        }
    }
    fn size_hint(&self) -> (usize, Option<usize>) {
        match self {
            Self::Keyed(events) => events.size_hint(),
            Self::Exact(events) => events.size_hint(),
        }
    }
}
impl ExactSizeIterator for InputIter<'_> {}

#[derive(Debug, Clone, Copy)]
pub(crate) struct PlacedInputEvent {
    time: SampleTime,
    payload: StampPayload,
}
impl PlacedInputEvent {
    pub(crate) const fn new(time: SampleTime, payload: StampPayload) -> Self {
        Self { time, payload }
    }
}
impl StampSource for PlacedInputEvent {
    fn stamp_time(self) -> SampleTime {
        self.time
    }
    fn stamp_payload(self) -> StampPayload {
        self.payload
    }
}

#[cfg(test)]
mod placement_original;
