//! Canonical root validation, independent of engine, frontend and file envelope.
//!
//! Candidate DTO fields are public boundary data. A validated ProjectDocument
//! exposes immutable access or transfers its data back into a candidate; the
//! native file service keeps application identity and runtime ownership separate.

#[path = "snapshot_storage/document.rs"]
mod snapshot_backing;

use std::collections::BTreeSet;

use perty_core::MidiChannel;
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
    #[serde(deserialize_with = "required_option")]
    pub seed: Option<ProjectSeed>,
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

    /// Borrow a captured DSP graph by its owned identity across patch, channel,
    /// master and return locations. No execution scope or owner processing is inferred.
    pub fn dsp_graph(&self, id: GraphId) -> Option<&GraphDefinition> {
        self.dsp_graph_capture(id).map(DspGraphCapture::graph)
    }
    /// Borrow the graph and its authored role/order from the same central census.
    pub fn dsp_graph_capture(&self, id: GraphId) -> Option<DspGraphCapture<'_>> {
        self.0
            .dsp_graph_captures()
            .find(|capture| capture.graph.id == id)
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
    /// The seed that everything random in the project plays from.
    pub fn effective_seed(&self) -> ProjectSeed {
        self.seed.unwrap_or(ProjectSeed::DEFAULT)
    }

    pub fn validate(mut self, assets: &CanonicalAssets) -> Result<ProjectDocument, DocumentError> {
        self.canonicalize();
        let _identities = self.walk()?.validate(&self.allocation)?;
        self.sampling.validate(&self.allocation, assets)?;
        self.validate_structure()?;
        self.validate_parameter_references()?;
        Ok(ProjectDocument(self))
    }

    pub fn canonicalize(&mut self) {
        self.tunings.sort_by_key(TuningDefinition::id);
        for graph in self.dsp_graphs_mut() {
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
        for graph in self.dsp_graphs() {
            graph.validate_script_bindings()?;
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
        for instrument in &self.instruments {
            validate_order(
                &instrument.channel.inserts,
                &instrument.channel.insert_order,
            )?;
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
        validate_order(&self.master.effects, &self.master.effect_order)?;
        for bus in &self.returns {
            validate_order(&bus.effects, &bus.effect_order)?;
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
