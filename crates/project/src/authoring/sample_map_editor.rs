//! Read-only native map projection and revision-qualified editor requests.
//!
//! Selection and leases are transient. Intents carry no publication authority;
//! Application must still allocate fresh IDs and validate the whole candidate.
use thiserror::Error;

use super::revision::{ExpectedRevision, OpenInstanceId, ProjectSnapshot};
use crate::{
    assets::{AssetEncoding, AssetError, CanonicalAsset, CanonicalAssetLease},
    identity::{ProjectNamespace, SampleId, SampleMapId, SampleZoneId},
    sampling::{SampleAsset, SampleMap, SampleZone, SampleZoneSettings, SamplingError},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ViewContext {
    instance: OpenInstanceId,
    namespace: ProjectNamespace,
    map: SampleMapId,
}

/// One editor's transient selection, never canonical project content.
///
/// ```compile_fail
/// use perty_project::authoring::sample_map_editor::SampleMapEditor;
/// let editor = SampleMapEditor::default();
/// let _ = serde_json::to_vec(&editor);
/// ```
#[derive(Debug, Default)]
#[must_use]
pub struct SampleMapEditor {
    context: Option<ViewContext>,
    presented: Option<ExpectedRevision>,
    selected: Option<SampleZoneId>,
}

#[derive(Debug, Error)]
pub enum SampleMapEditorError {
    #[error("sample map {0} is absent from the capture")]
    MissingMap(SampleMapId),
    #[error("zone {zone} does not belong to sample map {map}")]
    MissingZone {
        map: SampleMapId,
        zone: SampleZoneId,
    },
    #[error("sample {0} is absent from the capture")]
    MissingSample(SampleId),
    #[error("selection no longer matches the presented capture and map")]
    StaleSelection,
    #[error("a zone cannot be moved before itself")]
    OrderTarget,
    #[error("canonical waveform is unavailable: {0}")]
    Asset(#[from] AssetError),
    #[error("zone settings are invalid for the selected sample: {0}")]
    Sampling(#[from] SamplingError),
}

/// An opaque choice tied to the view that emitted it, not a free row ordinal.
#[derive(Debug, Clone)]
#[must_use]
pub struct SampleMapSelection {
    context: ViewContext,
    expected: ExpectedRevision,
    zone: Option<SampleZoneId>,
}

/// New-zone identity is deliberately absent from Append; Application allocates it.
#[derive(Debug, Clone, Copy, PartialEq)]
#[must_use]
pub enum SampleMapAction {
    Append {
        sample: SampleId,
        settings: SampleZoneSettings,
    },
    SetZone {
        zone: SampleZoneId,
        sample: SampleId,
        settings: SampleZoneSettings,
    },
    Remove {
        zone: SampleZoneId,
    },
    MoveBefore {
        zone: SampleZoneId,
        before: Option<SampleZoneId>,
    },
}

/// Checked request data. This does not mutate a candidate or authorize a commit.
#[derive(Debug, Clone)]
#[must_use]
pub struct SampleMapIntent {
    context: ViewContext,
    expected: ExpectedRevision,
    action: SampleMapAction,
}
impl SampleMapIntent {
    pub const fn expected(&self) -> ExpectedRevision {
        self.expected
    }
    pub const fn map(&self) -> SampleMapId {
        self.context.map
    }
    pub const fn action(&self) -> SampleMapAction {
        self.action
    }
}

/// Borrow the authored row directly; no independent mutable GUI map exists.
#[derive(Debug)]
#[must_use]
pub struct SampleMapView<'a> {
    snapshot: &'a ProjectSnapshot,
    map: &'a SampleMap,
    context: ViewContext,
    selected: Option<SampleZoneId>,
}

/// Only the selected immutable PCM asset is retained, not a whole project bank.
#[derive(Debug, Clone)]
#[must_use]
pub struct SampleMapWaveform {
    zone: SampleZone,
    lease: CanonicalAssetLease,
}
impl SampleMapWaveform {
    pub const fn zone(&self) -> SampleZone {
        self.zone
    }
    pub fn asset(&self) -> &CanonicalAsset {
        self.lease.asset()
    }
}

impl SampleMapEditor {
    /// Refresh against one immutable capture. Missing selection becomes absence;
    /// a new instance/map never inherits another context's equal local ID.
    pub fn view<'a>(
        &mut self,
        snapshot: &'a ProjectSnapshot,
        map: SampleMapId,
    ) -> Result<SampleMapView<'a>, SampleMapEditorError> {
        let Some(map) = find_map(snapshot, map) else {
            self.context = None;
            self.presented = None;
            self.selected = None;
            return Err(SampleMapEditorError::MissingMap(map));
        };
        let context = ViewContext {
            instance: snapshot.revision().instance(),
            namespace: snapshot.document().data().allocation.namespace(),
            map: map.id(),
        };
        if self.context != Some(context) {
            self.selected = None;
        } else {
            self.selected = self
                .selected
                .filter(|id| map.zones().iter().any(|zone| zone.id() == *id));
        }
        self.context = Some(context);
        self.presented = Some(snapshot.revision().expected());
        Ok(SampleMapView {
            snapshot,
            map,
            context,
            selected: self.selected,
        })
    }

    /// A request from an older rendered frame cannot change a newer session,
    /// even if its caller also supplies that older immutable snapshot.
    pub fn select(
        &mut self,
        snapshot: &ProjectSnapshot,
        selection: &SampleMapSelection,
    ) -> Result<(), SampleMapEditorError> {
        if self.context != Some(selection.context)
            || self.presented != Some(selection.expected)
            || snapshot.revision().expected() != selection.expected
            || snapshot.document().data().allocation.namespace() != selection.context.namespace
        {
            return Err(SampleMapEditorError::StaleSelection);
        }
        let map = find_map(snapshot, selection.context.map)
            .ok_or(SampleMapEditorError::MissingMap(selection.context.map))?;
        if let Some(id) = selection.zone {
            require_zone(map, id)?;
        }
        self.selected = selection.zone;
        Ok(())
    }
}

impl<'a> SampleMapView<'a> {
    pub const fn map(&self) -> &'a SampleMap {
        self.map
    }
    pub const fn expected(&self) -> ExpectedRevision {
        self.snapshot.revision().expected()
    }
    pub const fn selected(&self) -> Option<SampleZoneId> {
        self.selected
    }
    pub fn rows(&self) -> impl ExactSizeIterator<Item = &'a SampleZone> + DoubleEndedIterator {
        self.map.zones().iter()
    }
    pub fn sample(&self, id: SampleId) -> Result<&'a SampleAsset, SampleMapEditorError> {
        self.snapshot
            .document()
            .data()
            .sampling
            .samples()
            .iter()
            .find(|sample| sample.id() == id)
            .ok_or(SampleMapEditorError::MissingSample(id))
    }
    pub fn selection(
        &self,
        zone: Option<SampleZoneId>,
    ) -> Result<SampleMapSelection, SampleMapEditorError> {
        if let Some(id) = zone {
            require_zone(self.map, id)?;
        }
        Ok(SampleMapSelection {
            context: self.context,
            expected: self.expected(),
            zone,
        })
    }
    pub fn intent(&self, action: SampleMapAction) -> Result<SampleMapIntent, SampleMapEditorError> {
        match action {
            SampleMapAction::Append { sample, settings } => {
                self.validate_settings(sample, settings)?
            }
            SampleMapAction::SetZone {
                zone,
                sample,
                settings,
            } => {
                require_zone(self.map, zone)?;
                self.validate_settings(sample, settings)?;
            }
            SampleMapAction::Remove { zone } => {
                require_zone(self.map, zone)?;
            }
            SampleMapAction::MoveBefore { zone, before } => {
                require_zone(self.map, zone)?;
                if let Some(before) = before {
                    require_zone(self.map, before)?;
                    if before == zone {
                        return Err(SampleMapEditorError::OrderTarget);
                    }
                }
            }
        }
        Ok(SampleMapIntent {
            context: self.context,
            expected: self.expected(),
            action,
        })
    }
    pub fn waveform(&self) -> Result<Option<SampleMapWaveform>, SampleMapEditorError> {
        let Some(id) = self.selected else {
            return Ok(None);
        };
        let zone = *require_zone(self.map, id)?;
        let sample = self.sample(zone.sample())?;
        let lease = self
            .snapshot
            .assets()
            .lease(sample.pcm(), AssetEncoding::PcmF32LeV1)?;
        Ok(Some(SampleMapWaveform { zone, lease }))
    }
    fn validate_settings(
        &self,
        sample: SampleId,
        settings: SampleZoneSettings,
    ) -> Result<(), SampleMapEditorError> {
        let sample = self.sample(sample)?;
        let asset = self
            .snapshot
            .assets()
            .get(sample.pcm(), AssetEncoding::PcmF32LeV1)?;
        let frames = asset.pcm_shape().ok_or(AssetError::InvalidHeader)?.frames();
        settings.region().validate_source(frames)?;
        Ok(())
    }
}

fn find_map(snapshot: &ProjectSnapshot, id: SampleMapId) -> Option<&SampleMap> {
    snapshot
        .document()
        .data()
        .sampling
        .maps()
        .iter()
        .find(|map| map.id() == id)
}
fn require_zone(map: &SampleMap, zone: SampleZoneId) -> Result<&SampleZone, SampleMapEditorError> {
    map.zones()
        .iter()
        .find(|candidate| candidate.id() == zone)
        .ok_or(SampleMapEditorError::MissingZone {
            map: map.id(),
            zone,
        })
}
