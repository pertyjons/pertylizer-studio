//! One accepted gesture and its reports to the UI.
use super::*;
use perty_core::{midi::MidiChannel, units::DeviceSampleRate};
use perty_project::transport::TransportLoop;
use perty_render::owned_patch::jobs::MidiVelocityByte;

pub(super) enum Source {
    Capture(crate::app::analyze::Excerpt),
    Sample(crate::app::samples::Preview),
    /// With the channel and the velocity of a MIDI key.
    Key(
        InstrumentId,
        MidiNote,
        Option<(MidiChannel, MidiVelocityByte)>,
    ),
    MapKey(InstrumentId, MidiNote, MidiVelocityByte),
    Pattern(InstrumentId, MidiNote, sequence::Sequence),
    Arrangement {
        repeat: AtomicBool,
        seek: std::sync::Mutex<Option<SongTick>>,
        /// The part of the song to go around in.
        region: std::sync::Mutex<Option<TransportLoop>>,
        updates: Arc<ArrangementUpdates>,
    },
}

impl Source {
    pub(super) fn patch(&self) -> Option<(InstrumentId, MidiNote)> {
        match self {
            Self::Key(id, note, _) | Self::MapKey(id, note, _) | Self::Pattern(id, note, _) => {
                Some((*id, *note))
            }
            Self::Capture(_) | Self::Sample(_) | Self::Arrangement { .. } => None,
        }
    }

    pub(super) const fn is_midi_key(&self) -> bool {
        matches!(self, Self::Key(_, _, Some(_)))
    }

    /// The channel and the velocity that the first key starts with.
    pub(super) const fn onset(&self) -> (MidiChannel, MidiVelocityByte) {
        match self {
            Self::Key(_, _, Some(onset)) => *onset,
            Self::MapKey(_, _, velocity) => (MidiChannel::CH1, *velocity),
            _ => (MidiChannel::CH1, MidiVelocityByte::MAX),
        }
    }

    pub(super) const fn sequence(&self) -> Option<&sequence::Sequence> {
        match self {
            Self::Pattern(_, _, sequence) => Some(sequence),
            _ => None,
        }
    }

    /// The worker lets go of the gesture, so a recording that still waits ends.
    pub(super) fn close(&self, reason: &'static str) {
        if let Some(sequence) = self.sequence() {
            sequence.close(reason);
        }
    }

    pub(super) fn label(&self) -> String {
        match self {
            Self::Key(_, note, _) | Self::MapKey(_, note, _) => {
                super::super::keyboard::note_name(*note)
            }
            Self::Pattern(_, _, sequence) => format!("Pattern {}", sequence.id().as_u64()),
            Self::Capture(_) => "capture".into(),
            Self::Sample(_) => "sample".into(),
            Self::Arrangement { .. } => "arrangement".into(),
        }
    }
}

pub(super) struct Press {
    pub(super) output: Option<Arc<output::Gate>>,
    pub(super) missing_at_press: FrameCount,
    pub(super) source: Source,
    /// Keys that join or leave a held first key.
    pub(super) keys: sequence::Keys,
    pub(super) revision: ProjectRevision,
    pub(super) controls: live_edit::Lane,
    pub(super) latch: bool,
    pub(super) release: AtomicBool,
    pub(super) stop: AtomicBool,
    pub(super) load: Load,
}

impl Press {
    pub(super) fn same_output(&self, next: &Self) -> bool {
        match (&self.output, &next.output) {
            (None, None) => true,
            (Some(old), Some(new)) => Arc::ptr_eq(old, new),
            _ => false,
        }
    }

    pub(super) fn missed(&self) -> FrameCount {
        self.output.as_ref().map_or(FrameCount::ZERO, |gate| {
            FrameCount::new(
                gate.missing()
                    .as_u64()
                    .saturating_sub(self.missing_at_press.as_u64()),
            )
        })
    }

    pub(super) fn diagnostic(&self, text: String) -> String {
        if self.output.is_some()
            && let Some(reason) = device::shutdown_warning()
        {
            return reason.to_owned();
        }
        let missed = self.missed().as_u64();
        if missed == 0 {
            text
        } else {
            format!("{text} · Audio underrun: {missed} missing frames")
        }
    }

    pub(super) fn stopped(&self) -> bool {
        self.stop.load(Ordering::Acquire)
    }
    pub(super) fn released(&self) -> bool {
        self.release.load(Ordering::Acquire)
    }
}

pub(super) struct Request {
    pub(super) press: Arc<Press>,
    pub(super) snapshot: ProjectSnapshot,
}

pub(super) struct Report {
    pub(super) press: Arc<Press>,
    pub(super) event: Event,
}

pub(super) enum Event {
    /// A key still sounds. Nothing else changes while it is held.
    Sounding,
    SamplePosition(Vec<(SampleId, SampleFrame)>),
    Meters(updates::SeekGeneration, Arc<MixerLevels>),
    Position(SongTick),
    PatternPosition(PatternId, LoopPassIndex, ClipTick),
    /// A key played over the loop, at the position that was playing.
    Heard(sequence::Heard),
    Recording(capture::Live),
    Underrun(UnderrunReport),
    ArrangementPrepared(
        DeviceSampleRate,
        BTreeSet<LiveParameterTarget>,
        Option<String>,
    ),
    ArrangementUpdated(
        ProjectSnapshot,
        BTreeSet<LiveParameterTarget>,
        Option<String>,
    ),
    ArrangementLiveRejected(ProjectRevision),
    /// The plan of this revision cannot play.
    ArrangementWarning(ProjectRevision, String),
    /// Why a key of a chord is silent while the others play.
    KeyRefused(String),
    Bar(ProjectRevision, Option<String>),
    /// The loop cannot play this revision and goes on with an earlier one, for this reason.
    /// What there is to tell, and the part of it that holds for a newer revision too.
    BarRefused(ProjectRevision, String, Option<String>),
    Applied,
    /// A held key plays on with the settings of this project.
    SettingsTaken(ProjectSnapshot),
    /// A held key sounds as before the last change, for this reason.
    SettingsRefused(String),
    Prepared(
        DeviceSampleRate,
        BTreeSet<LiveParameterTarget>,
        Option<String>,
    ),
    Rendering(VoiceCount, Option<DeviceSampleRate>),
    Silent,
    Finished,
    TailLimit,
    Released(bool),
    Failed(String),
}
