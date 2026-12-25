//! Frozen interval projection from def62953; imports/visibility adapters only.
use super::*;
use std::collections::BTreeMap;
pub(super) fn project_intervals<T>(
    tempo: TempoMap,
    inputs: Vec<IntervalProjectionInput<T>>,
    limits: ProjectionLimits,
) -> Result<PreparedIntervalProjection<T>, IntervalProjectionError> {
    perty_script::validate_portable_note_environment()?;
    if inputs.len() > limits.inputs.get() {
        return Err(IntervalProjectionError::Inputs {
            required: ProjectionInputCount::new(inputs.len()),
            capacity: limits.inputs,
        });
    }
    let positive = inputs
        .iter()
        .filter(|input| matches!(input, IntervalProjectionInput::Interval { .. }))
        .count();
    let work = positive
        .checked_mul(2)
        .and_then(|n| n.checked_add(inputs.len()))
        .and_then(|n| n.checked_add(tempo.segment_count()))
        .filter(|n| *n <= limits.work.get())
        .map(ProjectionWork::new)
        .ok_or(IntervalProjectionError::Work {
            capacity: limits.work,
        })?;
    let mut points = OrderedPoints::default();
    let mut dispositions = Vec::with_capacity(inputs.len());
    for (index, input) in inputs.into_iter().enumerate() {
        let disposition = match input {
            IntervalProjectionInput::Omitted(payload) => {
                IntervalProjectionDisposition::Omitted(payload)
            }
            IntervalProjectionInput::Interval { interval, payload } => {
                let input = ProjectionInputIndex::new(index);
                let start = points.query(&tempo, interval.start(), input)?;
                let end = points.query(&tempo, interval.end(), input)?;
                if start == end {
                    IntervalProjectionDisposition::Collapsed(CollapsedInterval {
                        interval,
                        position: start,
                        payload,
                    })
                } else {
                    // OrderedPoints has checked start < end even against other
                    // intervals' nonadjacent, already observed endpoints.
                    IntervalProjectionDisposition::Interval(ProjectedInterval {
                        interval,
                        start,
                        end,
                        payload,
                    })
                }
            }
        };
        dispositions.push(disposition);
    }
    Ok(PreparedIntervalProjection {
        tempo,
        dispositions,
        work,
    })
}

#[derive(Default)]
pub(super) struct OrderedPoints(pub(super) BTreeMap<MusicalTick, PlanPosition>);
impl OrderedPoints {
    fn query(
        &mut self,
        tempo: &TempoMap,
        tick: MusicalTick,
        input: ProjectionInputIndex,
    ) -> Result<PlanPosition, IntervalProjectionError> {
        if let Some(position) = self.0.get(&tick) {
            return Ok(*position);
        }
        let position = tempo
            .position_of(tick)
            .map_err(|cause| IntervalProjectionError::Tempo { input, cause })?;
        self.record(tick, position)
            .map_err(|inversion| IntervalProjectionError::Order { input, inversion })?;
        Ok(position)
    }
    pub(super) fn record(
        &mut self,
        tick: MusicalTick,
        frame: PlanPosition,
    ) -> Result<(), ProjectionOrderInversion> {
        if let Some((&earlier_tick, &earlier_frame)) = self.0.range(..tick).next_back()
            && earlier_frame > frame
        {
            return Err(ProjectionOrderInversion {
                earlier_tick,
                earlier_frame,
                later_tick: tick,
                later_frame: frame,
            });
        }
        if let Some((&later_tick, &later_frame)) = self.0.range(tick..).next()
            && frame > later_frame
        {
            return Err(ProjectionOrderInversion {
                earlier_tick: tick,
                earlier_frame: frame,
                later_tick,
                later_frame,
            });
        }
        self.0.insert(tick, frame);
        Ok(())
    }
}
