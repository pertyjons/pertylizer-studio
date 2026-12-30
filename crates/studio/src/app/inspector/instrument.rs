//! The Inspector's instrument pages: identity, voices, playing and output.
mod credits;
mod formats;
mod identity;
mod output;
mod pages;
mod playing;
mod rows;
mod voices;
use super::{
    bindings::{Control, Edit, Follow, Number, Setting},
    page, titled,
};
use crate::components::status::Message;
use crate::{
    app::{SongOwner, keyboard::note_name},
    document::Error,
};
use credits::Credits;
#[cfg(test)]
use formats::decimals;
pub(super) use formats::key;
use formats::{Formats, gain, optional, tags};
use identity::Identity;
use output::Output;
use pert_ui::{
    Choice, Color, ColorPicker, InlineDecimal, InlineInteger, InputRejection, NumberFormat,
    NumberInputError, Property, PropertyGrid, Select, StateOwner, TextArea, TextField, Toggle,
    prelude::*,
};
use pert_ui_extras::SliderRange;
use perty_core::{
    midi::{MidiChannel, MidiNote},
    units::{Cents, Gain, Seconds, Semitones},
};
use perty_project::{
    authoring::{
        instrument_ranges::{GLIDE, MAX_VOICES, PREVIEW_OCTAVE, TRANSPOSE, TRIM, UNISON_DETUNE},
        operations::{
            InstrumentEdit, InstrumentProperty as P, ProjectOperation as Op, RoutingEdit,
        },
        parameter_domains::NativeRange,
    },
    document::{
        AllocationMode, AudioTap, AudioTapOwner, Author, ChannelMix, InstrumentCategory,
        InstrumentInstance, MidiChannelSelection, Oversampling, PatchMetadata, ProjectCandidate,
        StealingStrategy, TapPosition,
    },
    identity::InstrumentId,
    sampling::{KeyRange, UnitValue},
    tuning::TuningSelection,
    values::{
        AuthoredCents, GlideTime, LinearGain, Pan, PreviewOctave, ProjectColor, Transpose,
        VoiceLimit,
    },
};
use playing::Playing;
pub(in crate::app) use rows::category_name;
use rows::{area, categories, choice, name, switch, text};
use std::rc::Rc;
use voices::Voices;

const UNIT: NativeRange = NativeRange {
    minimum: 0.0,
    maximum: 1.0,
    minimum_inclusive: true,
    maximum_inclusive: true,
};
const BIPOLAR: NativeRange = NativeRange {
    minimum: -1.0,
    ..UNIT
};
const KEYS: NativeRange = NativeRange {
    maximum: 127.0,
    ..UNIT
};
/// Shown where an instrument has no color of its own.
const UNCOLORED: [u8; 4] = [128, 128, 128, 255];
const UNUSED: &str = "Saved with the project. Playback does not use it yet.";

pub(in crate::app) struct Settings {
    edit: Rc<Edit>,
    identity: Identity,
    credits: Credits,
    voices: Voices,
    playing: Playing,
    /// The key range as its slider shows it, beside the two exact keys.
    pair: Signal<SliderRange>,
    output: Output,
    formats: Formats,
}

fn set(instance: &InstrumentInstance, property: P) -> Op {
    Op::Instrument(InstrumentEdit::SetProperty {
        instrument: instance.id,
        property,
    })
}
fn credit(instance: &InstrumentInstance, change: impl FnOnce(&mut PatchMetadata)) -> Op {
    let mut metadata = instance.patch.metadata.clone();
    change(&mut metadata);
    Op::Instrument(InstrumentEdit::SetPatchMetadata {
        instrument: instance.id,
        patch: instance.patch.id,
        metadata,
    })
}
fn mix(instance: &InstrumentInstance, change: impl FnOnce(&mut ChannelMix)) -> Op {
    let mut mix = instance.channel.mix.clone();
    change(&mut mix);
    Op::Routing(RoutingEdit::SetChannelMix {
        instrument: instance.id,
        channel: instance.channel.id,
        mix,
    })
}

fn control<T>(name: &'static str, travel: NativeRange, reset: T) -> Control<T> {
    Control {
        name,
        travel,
        reset,
    }
}

impl Settings {
    pub(in crate::app) fn new(
        ui: &mut Runtime,
        owner: &SongOwner,
        status: &Signal<Message>,
        i: &InstrumentInstance,
    ) -> Result<Self, Error> {
        let edit = Rc::new(Edit {
            owner: owner.clone(),
            id: i.id,
            status: status.clone(),
        });
        Ok(Self {
            identity: Identity::new(ui, &edit, i),
            credits: Credits::new(ui, &edit, i),
            voices: Voices::new(ui, &edit, i)?,
            playing: Playing::new(ui, &edit, i)?,
            pair: ui.signal(super::key_range::interval(i.performance.key_range)?),
            output: Output::new(ui, &edit, i)?,
            formats: Formats::new(),
            edit,
        })
    }

    /// Every control in the order it follows the project.
    fn controls(&self) -> impl Iterator<Item = &dyn Follow> {
        self.identity
            .controls()
            .into_iter()
            .chain(self.credits.controls())
            .chain(self.voices.controls())
            .chain(self.playing.controls())
            .chain(self.output.controls())
    }

    /// Brings every control to the project's values.
    pub(in crate::app) fn follow(&self, instance: &InstrumentInstance) -> Result<(), RuntimeError> {
        follow_all(self.controls(), &self.pair, instance)
    }
}

/// Follows every control and then the key range slider. Returns the first error,
/// but one refusing control must not leave the others behind.
fn follow_all<'a>(
    controls: impl Iterator<Item = &'a dyn Follow>,
    pair: &Signal<SliderRange>,
    instance: &InstrumentInstance,
) -> Result<(), RuntimeError> {
    controls
        .map(|control| control.follow(instance))
        .fold(Ok(()), Result::and)
        .and(pair.set(super::key_range::interval(instance.performance.key_range)?))
}

#[cfg(test)]
mod tests;
