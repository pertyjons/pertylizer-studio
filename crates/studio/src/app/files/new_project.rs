//! What a new project starts with: one instrument that plays at once, its track and an
//! empty pattern.
use crate::{
    app::{patch::canvas::creation, phrase},
    document::{Error, Workspace},
};
use perty_core::{
    midi::{KeyRange, MidiNote},
    oscillator::Waveform,
    units::{Cents, Gain, Semitones},
};
use perty_project::{
    authoring::{
        operations::{
            AtomicEdit, BoundTrackDraft, ChannelDraft, FactoryConnection, FactoryEndpoint,
            FactoryNodePosition, GraphDraft, InstrumentDraft, NativeNodeFactory, NodeDraft,
            PatchDraft, ProjectOperation,
        },
        save::LoadedProject,
    },
    document::{
        AllocationMode, ChannelMix, InstrumentCategory, MidiChannelSelection, Oversampling,
        PatchMetadata, PerformanceSettings, StealingStrategy, TrackMetadata, TrackPerformanceMix,
    },
    sampling::UnitValue,
    tuning::TuningSelection,
    values::{LinearGain, Pan, PreviewOctave, ProjectColor},
};

const NAME: &str = "Saw";

pub(crate) fn new_project() -> Result<LoadedProject, Error> {
    let mut pattern = phrase::empty()?;
    pattern.name = "Pattern 1".into();
    Workspace::new_project(AtomicEdit::new(vec![
        ProjectOperation::CreateInstrument(Box::new(instrument()?)),
        ProjectOperation::CreatePattern(pattern),
    ]))
}

fn instrument() -> Result<InstrumentDraft, Error> {
    let unity = LinearGain::try_from(Gain::UNITY)?;
    let empty = GraphDraft {
        nodes: Vec::new(),
        connections: Vec::new(),
        output: None,
    };
    Ok(InstrumentDraft {
        name: NAME.into(),
        description: String::new(),
        category: InstrumentCategory::Uncategorized,
        color: None,
        performance: performance()?,
        trim: unity,
        patch: PatchDraft {
            metadata: PatchMetadata {
                name: NAME.into(),
                version: "1.0".into(),
                description: None,
                notes: None,
                author: None,
                color: None,
                tags: Vec::new(),
            },
            output_trim: unity,
            graph: voice()?,
        },
        channel: ChannelDraft {
            mix: ChannelMix {
                volume: UnitValue::MAX,
                pan: Pan::CENTER,
                mute: false,
            },
            graph: empty,
            order: Vec::new(),
        },
        track: Some(BoundTrackDraft {
            metadata: TrackMetadata {
                name: NAME.into(),
                description: String::new(),
                color: ProjectColor::new([54, 143, 190, 255]),
            },
            mix: TrackPerformanceMix {
                volume: UnitValue::try_from(0.5)?,
                pan: Pan::CENTER,
                mute: false,
            },
            sends: Vec::new(),
        }),
    })
}

fn performance() -> Result<PerformanceSettings, Error> {
    let zero = UnitValue::try_from(0.)?;
    Ok(PerformanceSettings {
        midi_channel: MidiChannelSelection::Omni {},
        key_range: KeyRange::new(MidiNote::new(0)?, MidiNote::new(127)?)?,
        transpose: Semitones::ZERO.try_into()?,
        max_voices: 16.try_into()?,
        allocation_mode: AllocationMode::Polyphonic,
        stealing_strategy: StealingStrategy::Oldest,
        oversampling: Oversampling::One,
        unison_detune: Cents::ZERO.try_into()?,
        unison_spread: zero,
        velocity_amp_sensitivity: UnitValue::MAX,
        velocity_filter_sensitivity: zero,
        tuning: TuningSelection::ProjectDefault {},
        preview_octave: PreviewOctave::new(0),
        glide_override: None,
        sidechain: None,
    })
}

/// Oscillator → Filter → Amplifier → Stereo Output, with an envelope on the amplifier.
fn voice() -> Result<GraphDraft, Error> {
    let mut nodes = Vec::new();
    for kind in [
        "oscillator",
        "filter",
        "envelope",
        "amplifier",
        "stereo_output",
    ] {
        let mut factory = creation::factory(kind, None)?;
        if let NativeNodeFactory::Oscillator(oscillator) = &mut factory {
            oscillator.waveform = Waveform::Sawtooth;
        }
        nodes.push(NodeDraft {
            description: String::new(),
            factory,
        });
    }
    let end = |node, port: &str| -> Result<FactoryEndpoint, Error> {
        Ok(FactoryEndpoint {
            node: FactoryNodePosition::new(node),
            port: port.to_owned().try_into()?,
        })
    };
    let mut connections = Vec::new();
    for (from, to, port) in [(0, 1, "in"), (1, 3, "in"), (2, 3, "cv"), (3, 4, "in")] {
        connections.push(FactoryConnection {
            from: end(from, "out")?,
            to: end(to, port)?,
        });
    }
    Ok(GraphDraft {
        nodes,
        connections,
        output: Some(end(4, "out")?),
    })
}

#[cfg(test)]
mod tests;
