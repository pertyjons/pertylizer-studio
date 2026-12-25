//! Actual copy-source custody. A standalone package never becomes a project snapshot.
use super::CopyIdentityError;
use crate::{
    assets::CanonicalAssets,
    authoring::revision::ProjectSnapshot,
    document::{DspGraphCapture, InstrumentInstance, ProjectDocument},
    editor::GraphLayout,
    format::package::ValidatedPackage,
    graph::DspGraphRole,
    identity::{AllocationState, GraphId, TuningId},
    sampling::SamplingData,
    standalone::{PackageResources, PresetContent, SourceContextCandidate, TemplateOrigin},
    tuning::TuningDefinition,
    values::GlideTime,
};
use std::sync::Arc;

#[derive(Debug)]
pub(super) enum CopySource {
    Project(ProjectSnapshot),
    Package {
        package: Arc<ValidatedPackage>,
        encoded_length: usize,
    },
}

impl CopySource {
    pub(super) fn package(package: Arc<ValidatedPackage>) -> Result<Self, CopyIdentityError> {
        let mut counter = Counter(0);
        match package.as_ref() {
            ValidatedPackage::Preset(preset) => serde_json::to_writer(&mut counter, preset.body()),
            ValidatedPackage::Template(template) => {
                serde_json::to_writer(&mut counter, template.body())
            }
        }
        .map_err(CopyIdentityError::SourceEncoding)?;
        Ok(Self::Package {
            package,
            encoded_length: counter.0,
        })
    }
    pub(super) fn project(&self) -> Result<&ProjectDocument, CopyIdentityError> {
        match self {
            Self::Project(snapshot) => Ok(snapshot.document()),
            Self::Package { .. } => Err(CopyIdentityError::ProjectSourceRequired),
        }
    }
    pub(super) fn encoded_length(&self) -> usize {
        match self {
            Self::Project(snapshot) => snapshot.encoded_length(),
            Self::Package { encoded_length, .. } => *encoded_length,
        }
    }
    pub(super) fn assets(&self) -> &CanonicalAssets {
        match self {
            Self::Project(snapshot) => snapshot.assets(),
            Self::Package { package, .. } => package.assets(),
        }
    }
    pub(super) fn allocation(&self) -> &AllocationState {
        match self {
            Self::Project(snapshot) => &snapshot.document().data().allocation,
            Self::Package { package, .. } => &resources(package).allocation,
        }
    }
    pub(super) fn sampling(&self) -> &SamplingData {
        match self {
            Self::Project(snapshot) => &snapshot.document().data().sampling,
            Self::Package { package, .. } => &resources(package).sampling,
        }
    }
    pub(super) fn tunings(&self) -> &[TuningDefinition] {
        match self {
            Self::Project(snapshot) => &snapshot.document().data().tunings,
            Self::Package { package, .. } => &resources(package).tunings,
        }
    }
    pub(super) fn instruments(&self) -> &[InstrumentInstance] {
        match self {
            Self::Project(snapshot) => &snapshot.document().data().instruments,
            Self::Package { package, .. } => match package.as_ref() {
                ValidatedPackage::Preset(preset) => match &preset.body().content {
                    PresetContent::Instrument(instrument) => {
                        std::slice::from_ref(instrument.as_ref())
                    }
                    PresetContent::Patch(_) => &[],
                },
                ValidatedPackage::Template(_) => &[],
            },
        }
    }
    pub(super) fn layouts(&self) -> &[GraphLayout] {
        match self {
            Self::Project(snapshot) => &snapshot.document().data().editor.layouts,
            Self::Package { package, .. } => match package.as_ref() {
                ValidatedPackage::Preset(preset) => &preset.body().layouts,
                ValidatedPackage::Template(template) => {
                    std::slice::from_ref(&template.body().layout)
                }
            },
        }
    }
    pub(super) fn inherited_tuning(&self) -> Option<TuningId> {
        match self {
            Self::Project(snapshot) => Some(snapshot.document().data().default_tuning),
            Self::Package { package, .. } => {
                context(package).and_then(|context| context.inherited_tuning)
            }
        }
    }
    pub(super) fn inherited_glide(&self) -> Option<GlideTime> {
        match self {
            Self::Project(snapshot) => Some(snapshot.document().data().default_glide),
            Self::Package { package, .. } => {
                context(package).and_then(|context| context.inherited_glide)
            }
        }
    }
    pub(super) const fn is_package(&self) -> bool {
        matches!(self, Self::Package { .. })
    }
    pub(super) fn dsp_graph(&self, id: GraphId) -> Option<DspGraphCapture<'_>> {
        match self {
            Self::Project(snapshot) => snapshot.document().dsp_graph_capture(id),
            Self::Package { package, .. } => match package.as_ref() {
                ValidatedPackage::Preset(preset) => {
                    let patch = match &preset.body().content {
                        PresetContent::Patch(patch) => patch.as_ref(),
                        PresetContent::Instrument(instrument) => {
                            if instrument.channel.inserts.id == id {
                                return Some(DspGraphCapture {
                                    graph: &instrument.channel.inserts,
                                    role: DspGraphRole::Channel,
                                    order: Some(&instrument.channel.insert_order),
                                });
                            }
                            &instrument.patch
                        }
                    };
                    (patch.graph.id == id).then_some(DspGraphCapture {
                        graph: &patch.graph,
                        role: DspGraphRole::Patch,
                        order: None,
                    })
                }
                ValidatedPackage::Template(template) => {
                    let body = template.body();
                    if body.graph.id != id {
                        return None;
                    }
                    match &body.origin {
                        TemplateOrigin::Unhosted {} => None,
                        TemplateOrigin::Captured {
                            role,
                            processing_order,
                        } => Some(DspGraphCapture {
                            graph: &body.graph,
                            role: *role,
                            order: processing_order.as_deref(),
                        }),
                    }
                }
            },
        }
    }
}

fn resources(package: &ValidatedPackage) -> &PackageResources {
    match package {
        ValidatedPackage::Preset(preset) => &preset.body().resources,
        ValidatedPackage::Template(template) => &template.body().resources,
    }
}

pub(super) fn context(package: &ValidatedPackage) -> Option<&SourceContextCandidate> {
    match package {
        ValidatedPackage::Preset(preset) => preset.body().source_context.as_ref(),
        ValidatedPackage::Template(template) => template.body().source_context.as_ref(),
    }
}

struct Counter(usize);
impl std::io::Write for Counter {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0 = self
            .0
            .checked_add(bytes.len())
            .ok_or_else(|| std::io::Error::other("copy source JSON size overflow"))?;
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
