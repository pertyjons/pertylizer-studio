//! Shared keyboard audition for the on-screen piano and focused editors.
//! Tracker implements its own step entry, chord recording and loop monitoring
//! in `roll/tracker/input.rs` (`Roll::tracker_key` and `Roll::chord`). It uses
//! this module for the physical key layout and audition lifetime.
use super::*;
use crate::app::playback::KeyOwner;
use crate::components::status::Message;
use perty_project::notes::NoteVelocity;

/// A physical key resolves at press time. Changing octave before release must
/// still release the note originally played.
pub(in crate::app) fn pitch(
    event: KeyEvent,
    keyboard: &KeyboardState,
    base: MidiNote,
) -> Option<MidiNote> {
    use KeyCode::*;
    if event.transition != KeyTransition::Released
        && (keyboard.modifiers().primary()
            || keyboard.modifiers().alt
            || (event.code == Comma && keyboard.modifiers() != Modifiers::default()))
    {
        return None;
    }
    let step = [
        KeyZ, KeyS, KeyX, KeyD, KeyC, KeyV, KeyG, KeyB, KeyH, KeyN, KeyJ, KeyM, Comma, KeyL, Period,
    ]
    .iter()
    .position(|key| *key == event.code)?;
    MidiNote::new(base.as_u8().checked_add(u8::try_from(step).ok()?)?).ok()
}

#[derive(Default)]
pub(in crate::app) struct Gesture {
    first: Option<(MidiNote, KeyOwner)>,
    down: Vec<(KeyCode, MidiNote, Option<KeyOwner>)>,
}

impl Gesture {
    pub(in crate::app) fn first(&self) -> Option<MidiNote> {
        self.first.as_ref().map(|(note, _)| *note)
    }

    fn owns(&self, player: &Controller) -> bool {
        self.first
            .as_ref()
            .is_some_and(|(_, owner)| owner.active(player) && player.held().is_some())
    }

    pub(in crate::app) fn pointer(
        &mut self,
        player: &Controller,
        instrument: InstrumentId,
        note: MidiNote,
    ) -> Result<bool, RuntimeError> {
        if self.first.is_some() || player.held().is_some() || !player.press(instrument, note)? {
            return Ok(false);
        }
        self.first = player.key_owner().map(|owner| (note, owner));
        Ok(true)
    }

    /// The tracker supplies a velocity to monitor keys over its pattern loop.
    pub(in crate::app) fn press(
        &mut self,
        player: &Controller,
        target: &ReadSignal<Option<InstrumentId>>,
        message: &crate::console::EditorStatus,
        key: KeyCode,
        note: MidiNote,
        monitor: Option<NoteVelocity>,
    ) -> Result<(), RuntimeError> {
        if self.down.iter().any(|(code, ..)| *code == key) {
            return Ok(());
        }
        if monitor.is_none() && (player.looping() || player.playing_arrangement()) {
            message.set(
                "Stop pattern or arrangement playback to audition the patch with these keys".into(),
            )?;
            return Ok(());
        }
        let mut monitored = None;
        if player.looping() {
            if let Some(velocity) = monitor {
                player.monitor(note, Some(velocity));
                monitored = player.key_owner();
            }
        } else if self.owns(player) {
            player.join(note)?;
        } else if !player.playing_arrangement() && player.held().is_none() {
            if let Some(instrument) = target.get()? {
                if let Some(reason) = player.refusal(instrument, note) {
                    message.set(Message::warning(reason))?;
                } else if player.press(instrument, note)? {
                    self.first = player.key_owner().map(|owner| (note, owner));
                }
            } else {
                message.set("Choose an instrument to audition".into())?;
            }
        }
        self.down.push((key, note, monitored));
        Ok(())
    }

    /// Returns true on the last release, when the tracker can commit a chord.
    pub(in crate::app) fn release(
        &mut self,
        player: &Controller,
        key: KeyCode,
    ) -> Result<bool, RuntimeError> {
        let Some(i) = self.down.iter().position(|(code, ..)| *code == key) else {
            return Ok(false);
        };
        let (_, note, monitored) = self.down.swap_remove(i);
        if monitored.is_some_and(|owner| owner.active(player)) {
            player.monitor(note, None);
        }
        if self.down.is_empty() {
            self.finish(player)?;
            Ok(true)
        } else {
            if self.owns(player) {
                player.leave(note);
            }
            Ok(false)
        }
    }

    pub(in crate::app) fn finish(&mut self, player: &Controller) -> Result<(), RuntimeError> {
        self.down.clear();
        let owned = self.owns(player);
        self.first = None;
        if owned {
            player.pointer_up()?;
        }
        Ok(())
    }

    pub(in crate::app) fn cancel(&mut self, player: &Controller) {
        if self.owns(player) {
            player.cancel_keyboard();
        }
        self.first = None;
        self.down.clear();
    }
}
