//! Off-thread contextual checks after root identity, role and structure validation.
use super::ParameterSelector;
use crate::{
    automation::{AbsoluteTarget, TargetOwner, TrackLaneTarget},
    document::{DocumentError, ProjectCandidate, Track},
    graph::NodeDefinition,
    identity_table::{EntityIdentity, IdentityTableError},
    mod_grid::{ModGridConfig, ModGridTarget},
    mod_matrix::ModulationSource,
    timeline::{ClipLane, Placement, RelativeTarget, TimelineError},
};
impl ProjectCandidate {
    pub(crate) fn validate_parameter_references(&self) -> Result<(), DocumentError> {
        for lane in &self.automation {
            self.validate_absolute(&lane.target, "project.automation.parameter")?;
        }
        for track in &self.tracks {
            let (lanes, target) = match track {
                Track::Instrument(track) => (&track.automation, None),
                Track::Automation(track) => (&track.automation, track.target.as_ref()),
            };
            for lane in lanes {
                match &lane.target {
                    TrackLaneTarget::Absolute(target) => {
                        self.validate_absolute(target, "track.automation.parameter")?
                    }
                    TrackLaneTarget::ThisTarget(parameter) => {
                        if let Some(owner) = target {
                            self.validate_parameter_owner(
                                owner,
                                parameter,
                                "track.this_target.parameter",
                            )?;
                        }
                    }
                }
            }
        }
        for placement in &self.placements {
            let lanes = match placement {
                Placement::Pattern(p) => {
                    &self
                        .patterns
                        .iter()
                        .find(|source| source.id == p.pattern)
                        .ok_or(TimelineError::Source)?
                        .automation
                }
                Placement::Automation(p) => {
                    &self
                        .automation_clips
                        .iter()
                        .find(|source| source.id == p.clip)
                        .ok_or(TimelineError::Source)?
                        .lanes
                }
            };
            for lane in lanes {
                self.validate_placed_parameter(placement, lane)?;
            }
        }
        for graph in self.dsp_patch_graphs() {
            let nodes: Vec<_> = graph.nodes.iter().collect();
            validate_node_parameter_selectors(&nodes)?;
        }
        for (chain, _) in self.dsp_effect_chains() {
            let nodes: Vec<_> = chain.nodes().collect();
            validate_node_parameter_selectors(&nodes)?;
        }
        for grid in &self.mod_grids {
            for node in &grid.data().nodes {
                if let ModGridConfig::Module { definition, .. } = &node.config
                    && let NodeDefinition::ModMatrix(matrix) = definition.as_ref()
                {
                    for slot in matrix.slots() {
                        let source = match &slot.source {
                            Some(ModulationSource::Parameter { address, .. }) => Some(address),
                            _ => None,
                        };
                        for address in source.into_iter().chain(slot.destination.as_ref()) {
                            let definition = grid
                                .module_definitions()
                                .find(|(id, _)| *id == address.node)
                                .map(|(_, definition)| definition)
                                .ok_or(DocumentError::Reference {
                                    field: "mod_grid.matrix.parameter",
                                    error: IdentityTableError::Missing(EntityIdentity::of(
                                        address.node,
                                    )),
                                })?;
                            let script = match definition {
                                NodeDefinition::Script(script) => Some(script),
                                _ => None,
                            };
                            address
                                .parameter
                                .validate_concrete(script)
                                .map_err(|cause| DocumentError::ParameterReference {
                                    field: "mod_grid.matrix.parameter",
                                    owner: TargetOwner::Node(address.node),
                                    cause,
                                })?;
                        }
                    }
                }
                if let ModGridConfig::Target {
                    target: ModGridTarget::Absolute(target),
                    ..
                } = &node.config
                {
                    self.validate_absolute(target, "mod_grid.target.parameter")?;
                }
                // Relative Mod Grid targets currently permit only fixed track
                // mix/pitch roles, not an arbitrary parameter selector.
            }
        }
        Ok(())
    }
    fn validate_absolute(
        &self,
        target: &AbsoluteTarget,
        field: &'static str,
    ) -> Result<(), DocumentError> {
        self.validate_parameter_owner(&target.owner, &target.parameter, field)
    }
    fn validate_parameter_owner(
        &self,
        owner: &TargetOwner,
        parameter: &ParameterSelector,
        field: &'static str,
    ) -> Result<(), DocumentError> {
        let script = if let TargetOwner::Node(id) = owner {
            let node =
                self.dsp_nodes()
                    .find(|node| node.id == *id)
                    .ok_or(DocumentError::Reference {
                        field,
                        error: IdentityTableError::Missing(EntityIdentity::of(*id)),
                    })?;
            script_definition(&node.definition)
        } else {
            None
        };
        parameter
            .validate_concrete(script)
            .map_err(|cause| DocumentError::ParameterReference {
                field,
                owner: owner.clone(),
                cause,
            })
    }
    fn validate_placed_parameter(
        &self,
        placement: &Placement,
        lane: &ClipLane,
    ) -> Result<(), DocumentError> {
        match &lane.target {
            RelativeTarget::Node { slot, parameter } => {
                let binding = placement
                    .bindings()
                    .iter()
                    .find(|binding| binding.slot == *slot)
                    .ok_or(TimelineError::Bindings)?;
                if let Some(node) = binding.node {
                    self.validate_parameter_owner(
                        &TargetOwner::Node(node),
                        parameter,
                        "placement.node.parameter",
                    )?;
                }
            }
            RelativeTarget::ThisTarget(parameter) => {
                if let Some(Track::Automation(track)) = self
                    .tracks
                    .iter()
                    .find(|track| track.id() == placement.track())
                    && let Some(owner) = &track.target
                {
                    self.validate_parameter_owner(
                        owner,
                        parameter,
                        "placement.this_target.parameter",
                    )?;
                }
            }
            RelativeTarget::ThisTrackPerformanceMix(_)
            | RelativeTarget::ThisTrackPitch
            | RelativeTarget::ThisSourceChannelMix(_)
            | RelativeTarget::ThisSourceInstanceTrim
            | RelativeTarget::ThisSourcePatchTrim => {}
        }
        Ok(())
    }
}

fn script_definition(definition: &NodeDefinition) -> Option<&crate::scripts::ScriptDefinition> {
    match definition {
        NodeDefinition::Script(script) => Some(script),
        NodeDefinition::Oscillator(_)
        | NodeDefinition::Amplifier(_)
        | NodeDefinition::Sampler(_)
        | NodeDefinition::ModMatrix(_)
        | NodeDefinition::AudioInput(_)
        | NodeDefinition::Chorus(_)
        | NodeDefinition::Compressor(_)
        | NodeDefinition::Delay(_)
        | NodeDefinition::Waveshaper(_)
        | NodeDefinition::Phaser(_)
        | NodeDefinition::Univibe(_)
        | NodeDefinition::Flanger(_)
        | NodeDefinition::EnsembleChorus(_)
        | NodeDefinition::TransientShaper(_)
        | NodeDefinition::CrossoverSplitter(_)
        | NodeDefinition::FrequencyShifter(_)
        | NodeDefinition::ModalResonator(_)
        | NodeDefinition::BbdDelay(_)
        | NodeDefinition::ReverseGateReverb(_)
        | NodeDefinition::GranularFx(_)
        | NodeDefinition::ShimmerReverb(_)
        | NodeDefinition::Vocoder(_)
        | NodeDefinition::SubOscillator(_)
        | NodeDefinition::AdditiveOsc(_)
        | NodeDefinition::AmFormant(_)
        | NodeDefinition::MechanicalNoise(_)
        | NodeDefinition::RingMod(_)
        | NodeDefinition::LadderFilter(_)
        | NodeDefinition::FormantFilter(_)
        | NodeDefinition::CombFilter(_)
        | NodeDefinition::BodyResonance(_)
        | NodeDefinition::EnvelopeFollower(_)
        | NodeDefinition::DriftGenerator(_)
        | NodeDefinition::BeatDetector(_)
        | NodeDefinition::ChaoticOsc(_)
        | NodeDefinition::Convolver(_)
        | NodeDefinition::Euclidean(_)
        | NodeDefinition::Fof(_)
        | NodeDefinition::FmSynth(_)
        | NodeDefinition::Fooglers(_)
        | NodeDefinition::FractalOsc(_)
        | NodeDefinition::GranularOsc(_)
        | NodeDefinition::KeyboardPanner(_)
        | NodeDefinition::KineticModulator(_)
        | NodeDefinition::LaSynth(_)
        | NodeDefinition::MathOscillator(_)
        | NodeDefinition::PadSynth(_)
        | NodeDefinition::PhaseVocoder(_)
        | NodeDefinition::PitchTracker(_)
        | NodeDefinition::RandomGates(_)
        | NodeDefinition::SidOscillator(_)
        | NodeDefinition::SpatialPanner(_)
        | NodeDefinition::SpectralBlur(_)
        | NodeDefinition::TuringMachine(_)
        | NodeDefinition::VectorMixer(_)
        | NodeDefinition::VocalTract(_)
        | NodeDefinition::VoiceSynth(_)
        | NodeDefinition::MidSide(_)
        | NodeDefinition::TiltEq(_)
        | NodeDefinition::AudioUtility(_)
        | NodeDefinition::NoiseGate(_)
        | NodeDefinition::SlewLimiter(_)
        | NodeDefinition::SampleHold(_)
        | NodeDefinition::ClockDivider(_)
        | NodeDefinition::Attenuverter(_)
        | NodeDefinition::Distortion(_)
        | NodeDefinition::Envelope(_)
        | NodeDefinition::Eq(_)
        | NodeDefinition::Filter(_)
        | NodeDefinition::Lfo(_)
        | NodeDefinition::Limiter(_)
        | NodeDefinition::Mixer(_)
        | NodeDefinition::Mseg(_)
        | NodeDefinition::Noise(_)
        | NodeDefinition::Reverb(_)
        | NodeDefinition::StereoOutput(_)
        | NodeDefinition::LevelMeter(_)
        | NodeDefinition::Oscilloscope(_)
        | NodeDefinition::SignalMonitor(_)
        | NodeDefinition::SpectrumAnalyzer(_)
        | NodeDefinition::WavetableOscillator(_) => None,
    }
}

fn validate_node_parameter_selectors(
    nodes: &[&crate::graph::GraphNode],
) -> Result<(), DocumentError> {
    for node in nodes {
        if let NodeDefinition::ModMatrix(matrix) = &node.definition {
            for slot in matrix.slots() {
                let source = match &slot.source {
                    Some(ModulationSource::Parameter { address, .. }) => Some(address),
                    _ => None,
                };
                for (address, field) in source
                    .into_iter()
                    .map(|address| (address, "mod_matrix.source.parameter"))
                    .chain(
                        slot.destination
                            .as_ref()
                            .map(|address| (address, "mod_matrix.destination.parameter")),
                    )
                {
                    let target = nodes
                        .iter()
                        .find(|target| target.id == address.node)
                        .ok_or(DocumentError::Reference {
                            field,
                            error: IdentityTableError::Missing(EntityIdentity::of(address.node)),
                        })?;
                    address
                        .parameter
                        .validate_concrete(script_definition(&target.definition))
                        .map_err(|cause| DocumentError::ParameterReference {
                            field,
                            owner: TargetOwner::Node(address.node),
                            cause,
                        })?;
                }
            }
        }
    }
    Ok(())
}
