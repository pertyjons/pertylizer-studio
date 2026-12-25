//! Authored transport-clock policy and independently selected section copies.

use super::{CopyContext, CopyModelBindings, CopyModelError, graph::owned};
use crate::{
    identity::EntityKind,
    identity_table::EntityIdentity,
    transport::{Meter, MeterChange, Section, TempoChange, TempoShape, Transport, TransportLoop},
};
use std::collections::BTreeSet;

/// Explicit clock-data choice; section selection is independent of this policy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransportClockCopy {
    KeepDestination,
    CopySource,
}
impl CopyContext {
    /// Combine selected fresh sections with captured destination sections under
    /// the explicit clock policy. Attach this and the plan allocation to one
    /// candidate, check destination custody and validate before publication.
    /// Copying equal clock values does not force a new document revision.
    pub fn copy_transport(
        &self,
        bindings: &CopyModelBindings<'_>,
        clock: TransportClockCopy,
    ) -> Result<Transport, CopyModelError> {
        bindings.check_plan(self)?;
        let source = &self.source.project()?.data().transport;
        let Transport {
            default_tempo: _,
            tempo_changes: _,
            default_meter: _,
            meter_changes: _,
            loop_region: _,
            sections,
        } = source;
        let generated = sections
            .iter()
            .filter(|s| self.closure.contains(s.id))
            .map(|section| {
                let Section {
                    id,
                    name,
                    kind,
                    start,
                    length,
                    color,
                } = section;
                Ok(Section {
                    id: owned(self, *id)?,
                    name: name.clone(),
                    kind: *kind,
                    start: *start,
                    length: *length,
                    color: *color,
                })
            })
            .collect::<Result<Vec<_>, CopyModelError>>()?;
        let mut expected: BTreeSet<_> = self
            .mappings()
            .filter(|(s, _)| s.kind() == EntityKind::Section)
            .map(|(_, d)| d)
            .collect();
        for section in &generated {
            let id = EntityIdentity::of(section.id);
            if !expected.remove(&id) {
                return Err(CopyModelError::SectionCoverage(id));
            }
        }
        if let Some(missing) = expected.first() {
            return Err(CopyModelError::SectionCoverage(*missing));
        }
        let destination = &self.destination.document().data().transport;
        let selected = match clock {
            TransportClockCopy::KeepDestination => destination,
            TransportClockCopy::CopySource => source,
        };
        let Transport {
            default_tempo,
            tempo_changes,
            default_meter,
            meter_changes,
            loop_region,
            sections: _,
        } = selected;
        classify_meter(default_meter);
        let tempo_changes = tempo_changes
            .iter()
            .map(|change| {
                let TempoChange { at, bpm, shape } = change;
                TempoChange {
                    at: *at,
                    bpm: *bpm,
                    shape: match shape {
                        TempoShape::Step => TempoShape::Step,
                        TempoShape::LinearPeriod => TempoShape::LinearPeriod,
                    },
                }
            })
            .collect();
        let meter_changes = meter_changes
            .iter()
            .map(|change| {
                let MeterChange { at, meter } = change;
                classify_meter(meter);
                MeterChange {
                    at: *at,
                    meter: *meter,
                }
            })
            .collect();
        let loop_region = loop_region.map(|region| {
            let TransportLoop {
                start,
                end,
                enabled,
            } = region;
            TransportLoop {
                start,
                end,
                enabled,
            }
        });
        let mut sections: Vec<_> = destination
            .sections
            .iter()
            .cloned()
            .chain(generated)
            .collect();
        sections.sort_by_key(|section| section.start);
        Ok(Transport {
            default_tempo: *default_tempo,
            tempo_changes,
            default_meter: *default_meter,
            meter_changes,
            loop_region,
            sections,
        })
    }
}
fn classify_meter(meter: &Meter) {
    let Meter {
        numerator: _,
        denominator: _,
    } = meter;
}

impl super::CopyIdentityPlan {
    /// Combine selected fresh sections with captured destination sections under
    /// the explicit clock policy. Attach this and the plan allocation to one
    /// candidate, check destination custody and validate before publication.
    /// Copying equal clock values does not force a new document revision.
    pub fn copy_transport(
        &self,
        bindings: &CopyModelBindings<'_>,
        clock: TransportClockCopy,
    ) -> Result<Transport, CopyModelError> {
        self.context.copy_transport(bindings, clock)
    }
}
