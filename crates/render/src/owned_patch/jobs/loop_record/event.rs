//! Recording sources and the events they deliver.
use super::*;

/// Stable identity for one bound concurrent input source within a loop recording session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[must_use]
pub struct RecordingSourceId(NonZeroU64);

impl RecordingSourceId {
    pub fn try_new(value: u64) -> Result<Self, JobError> {
        NonZeroU64::new(value)
            .map(Self)
            .ok_or_else(|| preparation("Recording source ID must be nonzero"))
    }

    pub const fn as_u64(self) -> u64 {
        self.0.get()
    }
}

/// Explicit initial controller state supplied when binding a live recording source.
///
/// Unknown held-key or pedal state is refused at bind time so a take can never silently
/// misattribute pre-existing held keys or fabricate pedal state.
#[derive(Debug, Clone, PartialEq, Eq)]
#[must_use]
pub enum CaptureSourceInitialState {
    /// Known physical state at bind time.
    Known {
        held_keys: BTreeSet<MidiNote>,
        sustain_pressed: bool,
    },
    /// Physical state could not be established; always refused on bind.
    Unknown,
}

impl CaptureSourceInitialState {
    /// Convenience constructor for a known clean source with no keys or sustain held.
    pub const fn all_released() -> Self {
        Self::Known {
            held_keys: BTreeSet::new(),
            sustain_pressed: false,
        }
    }

    /// Construct a known initial state carrying caller-observed held keys and sustain state.
    pub const fn known(held_keys: BTreeSet<MidiNote>, sustain_pressed: bool) -> Self {
        Self::Known {
            held_keys,
            sustain_pressed,
        }
    }
}

/// Typed live input event offered to an armed loop recording session.
#[derive(Debug, Clone, Copy, PartialEq)]
#[must_use]
pub enum CaptureSourceEvent {
    NoteOn {
        key: MidiNote,
        velocity: NoteVelocity,
    },
    NoteOff {
        key: MidiNote,
    },
    /// Sustain pedal (MIDI CC 64). Recorded as raw pedal observation; never extends key-off.
    SustainPedal {
        pressed: bool,
    },
    /// Unsupported MIDI message (e.g. arbitrary CC/expression/aftertouch): refused explicitly
    /// while keeping all other captured notes and passes intact.
    UnsupportedMidi {
        status: u8,
        data1: u8,
        data2: u8,
    },
}

/// Per-event capture outcome, independent of monitoring voice admission.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub enum CaptureEventDisposition {
    /// Event was captured into the bounded raw take log.
    Recorded {
        pass: RecordedPassId,
        occurrence: Option<RecordedOccurrence>,
    },
    /// Event arrived during count-in before recording opened (not captured into take).
    CountInIgnored,
    /// Source was not bound to the active recording session.
    RefusedUnknownSource,
    /// Source was already fenced at or before the event's timestamp.
    RefusedSourceFenced,
    /// Event timestamp precedes the armed capture origin.
    RefusedBeforeWindow,
    /// Event timestamp falls behind the producer frontier by more than `lateness_allowance`.
    RefusedLateInput { late_by: FrameCount },
    /// Event timestamp lies beyond the armed `max_passes` window.
    RefusedPassLimitReached,
    /// Event timestamp could not be mapped by the loop clock (e.g. across a seek/stop gap).
    RefusedUnmappableTimestamp,
    /// Zero/silent velocity note-on refused without erasing prior capture.
    RefusedSilentVelocity,
    /// Note-off without a matching active or pre-held key on this source.
    RefusedUnmatchedRelease,
    /// An onset, or a release of a key that is down, lies before the last recorded onset or
    /// release of that key.
    RefusedOutOfOrder,
    /// Unsupported expression/CC data refused while preserving the take.
    RefusedUnsupportedData { status: u8, data1: u8, data2: u8 },
    /// Bounded raw capture event budget reached; already-captured notes still retain reserved
    /// release slots so their `NoteOff` events project cleanly.
    RefusedCapacityExhausted,
}

/// Combined result of pushing one live event into an armed recording session.
#[derive(Debug, Clone, PartialEq, Eq)]
#[must_use]
pub struct CapturedInputOutcome {
    pub capture: CaptureEventDisposition,
    /// Monitoring outcome when `monitor_input` is enabled and the event is a key onset/release.
    /// A monitoring refusal never invalidates or erases `capture`.
    pub monitor: Option<MonitorDispatchOutcome>,
}
