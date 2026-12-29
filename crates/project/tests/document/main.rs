#[path = "../support/denormal.rs"]
mod denormal;

#[path = "../support/native_configurations.rs"]
mod native_configurations;

#[path = "../support/script_binding_targets.rs"]
mod script_binding_targets;
use perty_core::{Cents, DeviceSampleRate, Gain, Hertz, MidiChannel, MidiNote, Seconds, Semitones};
use perty_project::choices::{AntiAliasMode, FmMode, PlayDirection, SamplerPlayMode, Waveform};
use perty_project::{
    assets::{
        CanonicalAsset, CanonicalAssets, PcmShape, SourceChannelCount, SourceFrameCount,
        SourceSampleRate,
    },
    authoring::{AllocationAuthority, AllocationBatch},
    automation::{
        AbsoluteTarget, AutomationCurve, AutomationPoint, CurveStrength, ProjectAutomationLane,
        SongTick, TargetOwner, TrackAutomationLane, TrackLaneTarget,
    },
    document::*,
    editor::*,
    graph::*,
    identity::*,
    identity_table::{EntityIdentity, EntityOwner, IdentityTableError},
    note_clock::*,
    note_placement_clock::*,
    notes::*,
    patterns::*,
    sampling::*,
    transport::*,
    tuning::*,
    values::*,
};
use serde_json::{Value, json};

mod arpeggiator;
use arpeggiator::*;
mod closures;
mod dependencies;
mod exact_conformance;
mod fixtures;
use fixtures::*;
mod frame_projection;
use frame_projection::*;
mod generated;
use generated::*;
mod intervals;
use intervals::*;
mod note_delay;
mod note_grid;
use note_grid::*;
mod note_grid_analysis;
mod note_scripts;
use note_scripts::*;
mod occurrences;
mod placement_clock;
mod prepared_sources;
mod project_clock;
mod root;
mod root_references;
use root_references::*;
mod saved_scripts;
use saved_scripts::*;
mod shaping;
use shaping::*;
mod timeline;
use timeline::*;
mod timeline_time;
mod transform_effects;
mod transforms;
use transforms::*;

mod complete_copy_conformance;
mod copy_bus_conformance;
mod copy_editor_conformance;
mod copy_graph_conformance;
mod copy_identity_conformance;
mod copy_instrument_conformance;
mod copy_note_grid_conformance;
mod copy_sampling_conformance;
mod copy_timeline_conformance;
mod copy_transport_conformance;
mod copy_tuning_conformance;
mod independent_copy_conformance;
mod mod_matrix_conformance;
mod native_configuration_conformance;
mod revision_conformance;
mod saved_logical_parameter_sources;
mod script_binding_constant_conformance;
mod script_parameter_values_conformance;

// Requested-graph conformance only: Scripts, native LFOs and output all run Global.
// This module is not a production compiler or an owner-scope/gain-stage lowerer.
mod mod_grid_root_conformance;
mod saved_script_graph;

#[path = "../support/reference_copy_cases.rs"]
mod reference_copy_cases;

#[path = "../support/pattern_graph_analysis.rs"]
mod pattern_graph_analysis;
