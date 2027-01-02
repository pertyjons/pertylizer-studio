//! Canonical root validation, independent of engine, frontend and file envelope.
//!
//! Candidate DTO fields are public boundary data. A validated ProjectDocument
//! exposes immutable access or transfers its data back into a candidate; the
//! native file service keeps application identity and runtime ownership separate.

use std::collections::BTreeSet;

use perty_core::midi::MidiChannel;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::{
    assets::CanonicalAssets,
    automation::{
        AutomationError, ProjectAutomationLane, TargetOwner, TrackAutomationLane, TrackLaneTarget,
        validate_points,
    },
    editor::EditorMetadata,
    graph::GraphDefinition,
    identity::{
        AllocationState, BusId, ChannelId, GraphId, InstrumentId, PatchId, PersistentId, TrackId,
        TuningId,
    },
    identity_table::{
        EntityDeclaration, EntityIdentity, EntityOwner, IdentityTable, IdentityTableError,
    },
    sampling::{KeyRange, SamplingData, SamplingError, UnitValue},
    schema::required_option,
    tuning::{TuningDefinition, TuningSelection},
    values::{
        AuthoredCents, GlideTime, LinearGain, Pan, PreviewOctave, ProjectColor, ProjectSeed,
        Transpose, VoiceLimit,
    },
};

mod error;
pub use error::*;
mod graphs;
pub use graphs::*;
mod instruments;
pub use instruments::*;
mod tracks;
pub use tracks::*;
mod walk;
pub use walk::Use;
pub(crate) use walk::*;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Author {
    pub name: String,
    pub email: String,
    pub website: String,
    pub license: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectMetadata {
    pub name: String,
    pub description: String,
    /// V1's free-form song author is independent of structured project credit.
    pub song_author: String,
    #[serde(deserialize_with = "required_option")]
    pub author: Option<Author>,
}

/// Boundary candidate, not a validated live document. The archive reader validates it
/// before it becomes a [`ProjectDocument`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectCandidate {
    pub allocation: AllocationState,
    pub seed: ProjectSeed,
    pub metadata: ProjectMetadata,
    pub default_glide: GlideTime,
    pub default_tuning: TuningId,
    pub tunings: Vec<TuningDefinition>,
    pub sampling: SamplingData,
    pub patterns: Vec<crate::patterns::Pattern>,
    pub note_graphs: Vec<crate::note_grid::NoteGrid>,
    /// Ordered invocation pool; each definition requires Mod Grid version 2.
    pub mod_grids: Vec<crate::mod_grid::ModGridDefinition>,
    pub automation_clips: Vec<crate::timeline::AutomationClip>,
    pub placements: Vec<crate::timeline::Placement>,
    pub transport: crate::transport::Transport,
    pub instruments: Vec<InstrumentInstance>,
    pub tracks: Vec<Track>,
    pub master: MasterBus,
    pub returns: Vec<ReturnBus>,
    pub automation: Vec<ProjectAutomationLane>,
    pub editor: EditorMetadata,
}

/// Immutable validated snapshot of the currently implemented root schema.
/// It is not Deserialize: all candidates need census and asset validation.
///
/// ```compile_fail
/// use perty_project::document::ProjectDocument;
/// let unchecked: ProjectDocument = serde_json::from_str("{}").unwrap();
/// ```
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(transparent)]
#[must_use]
pub struct ProjectDocument(ProjectCandidate);
impl ProjectDocument {
    pub const fn data(&self) -> &ProjectCandidate {
        &self.0
    }

    /// Borrow a captured DSP patch graph by its owned identity.
    pub fn dsp_graph(&self, id: GraphId) -> Option<&GraphDefinition> {
        self.0.dsp_patch_graphs().find(|graph| graph.id == id)
    }
    /// Borrow an ordered effect chain by its owned identity across channel, master and return buses.
    pub fn effect_chain(&self, id: GraphId) -> Option<&crate::graph::EffectChain> {
        self.0
            .dsp_effect_chains()
            .find_map(|(chain, _)| (chain.id == id).then_some(chain))
    }
    /// Borrow a patch graph or effect chain together with its authored role.
    pub fn dsp_container(&self, id: GraphId) -> Option<DspContainer<'_>> {
        self.0
            .dsp_containers()
            .find(|container| container.id() == id)
    }
    pub fn candidate(&self) -> ProjectCandidate {
        self.0.clone()
    }
    /// Transfer validated authored data into a new boundary without duplicating it.
    pub fn into_candidate(self) -> ProjectCandidate {
        self.0
    }
    pub fn identity_table(&self) -> Result<IdentityTable, DocumentError> {
        self.0.walk()?.validate(&self.0.allocation)
    }
}

impl ProjectCandidate {
    pub fn validate(mut self, assets: &CanonicalAssets) -> Result<ProjectDocument, DocumentError> {
        self.canonicalize();
        let _identities = self.walk()?.validate(&self.allocation)?;
        self.sampling.validate(&self.allocation, assets)?;
        for node in self.dsp_nodes() {
            if let Some((sample_id, region)) = node.definition.sample_region() {
                let sample = self
                    .sampling
                    .samples()
                    .iter()
                    .find(|sample| sample.id() == sample_id)
                    .ok_or(crate::sampling::SamplingError::MissingSample(sample_id))?;
                let frames = sample.validate_assets(assets)?;
                region.validate_source(frames)?;
            }
            // Enforce shared device-rate-independent sample duration limits (Claude M1).
            match &node.definition {
                crate::graph::NodeDefinition::Convolver(conv) => {
                    if let crate::native::IrSource::Sample { sample, region, .. } = conv.source
                        && let Some(asset) = self
                            .sampling
                            .samples()
                            .iter()
                            .find(|s| s.id() == sample)
                            .and_then(|s| {
                                assets
                                    .get(s.pcm(), crate::assets::AssetEncoding::PcmF32LeV1)
                                    .ok()
                            })
                        && let Some(shape) = asset.pcm_shape()
                    {
                        let count = region.map_or(shape.frames().as_u64(), |r| r.length().as_u64());
                        let rate = f64::from(shape.rate().as_device_rate().as_u32());
                        let max = perty_core::sampler::convolver_max_ir_frames(rate) as u64;
                        if count == 0 || count > max {
                            return Err(DocumentError::SampleLengthLimit {
                                node: node.id,
                                kind: "convolver impulse response",
                            });
                        }
                    }
                }
                crate::graph::NodeDefinition::GranularOsc(gran) => {
                    if let crate::native::GranularSource::Sample { sample, region, .. } =
                        gran.source
                        && let Some(asset) = self
                            .sampling
                            .samples()
                            .iter()
                            .find(|s| s.id() == sample)
                            .and_then(|s| {
                                assets
                                    .get(s.pcm(), crate::assets::AssetEncoding::PcmF32LeV1)
                                    .ok()
                            })
                        && let Some(shape) = asset.pcm_shape()
                    {
                        let count = region.map_or(shape.frames().as_u64(), |r| r.length().as_u64());
                        let rate = f64::from(shape.rate().as_device_rate().as_u32());
                        let max = perty_core::sampler::granular_max_frames(rate) as u64;
                        if count > max {
                            return Err(DocumentError::SampleLengthLimit {
                                node: node.id,
                                kind: "granular sample",
                            });
                        }
                    }
                }
                _ => {}
            }
        }
        self.validate_structure()?;
        self.validate_parameter_references()?;
        Ok(ProjectDocument(self))
    }

    pub fn canonicalize(&mut self) {
        self.tunings.sort_by_key(TuningDefinition::id);
        for graph in self.dsp_patch_graphs_mut() {
            graph.canonicalize();
        }
        self.note_graphs.sort_by_key(|graph| graph.id);
        for graph in &mut self.note_graphs {
            graph.canonicalize();
        }
        self.patterns.sort_by_key(|pattern| pattern.id);
        for pattern in &mut self.patterns {
            pattern.canonicalize();
        }
        self.automation_clips.sort_by_key(|clip| clip.id);
        for clip in &mut self.automation_clips {
            clip.canonicalize();
        }
        for placement in &mut self.placements {
            placement.canonicalize();
        }
        self.transport.canonicalize();
        self.editor.canonicalize();
    }

    fn validate_structure(&self) -> Result<(), DocumentError> {
        for grid in &self.mod_grids {
            let modules = grid.module_definitions().collect::<Vec<_>>();
            for (node, definition) in &modules {
                definition.for_each_script(*node, &mut |owner, script| {
                    script
                        .bindings()
                        .validate_in_nodes(&modules)
                        .map_err(|cause| DocumentError::ScriptBinding { owner, cause })
                })?;
            }
            for node in &grid.data().nodes {
                if let crate::mod_grid::ModGridConfig::AudioTap {
                    source: crate::mod_grid::ModGridAudioTap::TrackSourceChannel { track, .. },
                } = node.config
                    && !self.tracks.iter().any(|candidate| matches!(candidate, Track::Instrument(value) if value.id == track)) {
                    return Err(DocumentError::ModGridTapRole { node: node.id, track });
                }
            }
        }
        for graph in self.dsp_patch_graphs() {
            graph.validate_script_bindings()?;
        }
        for (chain, _) in self.dsp_effect_chains() {
            chain.validate_script_bindings()?;
        }
        let returns: BTreeSet<_> = self.returns.iter().map(|bus| bus.id).collect();
        for track in &self.tracks {
            let (lanes, relative_allowed) = match track {
                Track::Instrument(track) => {
                    let mut targets = BTreeSet::new();
                    for send in &track.sends {
                        if !targets.insert(send.target) {
                            return Err(DocumentError::DuplicateSend {
                                source_entity: EntityIdentity::of(track.id),
                                target: send.target,
                            });
                        }
                        if !returns.contains(&send.target) {
                            return Err(DocumentError::SendRole(send.target));
                        }
                    }
                    (&track.automation, false)
                }
                Track::Automation(track) => (&track.automation, true),
            };
            for lane in lanes {
                validate_points(&lane.points)?;
                if !relative_allowed && matches!(lane.target, TrackLaneTarget::ThisTarget(_)) {
                    return Err(AutomationError::RelativeOwner.into());
                }
            }
        }
        for lane in &self.automation {
            validate_points(&lane.points)?;
        }
        for bus in &self.returns {
            let mut targets = BTreeSet::new();
            for send in &bus.sends {
                if !targets.insert(send.target) {
                    return Err(DocumentError::DuplicateSend {
                        source_entity: EntityIdentity::of(bus.id),
                        target: send.target,
                    });
                }
                if !returns.contains(&send.target) {
                    return Err(DocumentError::SendRole(send.target));
                }
            }
        }
        for graph in &self.note_graphs {
            graph.validate_structure()?;
        }
        for pattern in &self.patterns {
            pattern.validate_structure()?;
        }
        for clip in &self.automation_clips {
            crate::timeline::validate_lanes(&clip.lanes)?;
        }
        for placement in &self.placements {
            placement.validate_structure(&self.patterns, &self.automation_clips, &self.tracks)?;
        }
        self.transport.validate_structure()?;
        self.editor.validate_structure(&self.instruments)?;
        Ok(())
    }
}
