//! Recording over the running loop, and the take that sounds with it.
use super::*;
use perty_project::notes::ClipTick;
use perty_render::owned_patch::jobs::OverlayNote;
use sequence::Sequence;

/// The parts of a finished take, in the pattern they were played over.
pub(in crate::app) type Kept = Option<Rc<(PatternId, Vec<Part>)>>;

impl Controller {
    /// The take that is being recorded.
    pub(in crate::app) fn recording(&self) -> ReadSignal<Option<Rc<Live>>> {
        self.state.recording.read_only()
    }
    /// Whether keys belong to a take: from the request to record until the take is handed
    /// over, also while the worker has yet to begin and nothing is shown.
    pub(in crate::app) fn taking(&self) -> bool {
        self.with_loop(Sequence::is_taking).unwrap_or(false)
    }
    pub(in crate::app) fn kept(&self) -> Signal<Kept> {
        self.state.kept.clone()
    }

    /// Everything to draw beside the notes of a pattern.
    pub(in crate::app) fn played_parts(
        &self,
        cx: &mut pert_ui::component::UpdateContext,
        pattern: PatternId,
        length: perty_project::notes::TickSpan,
        now: Option<(LoopPassIndex, ClipTick)>,
    ) -> Result<Vec<Part>, RuntimeError> {
        if let Some(live) = cx.read_paint(&self.recording())? {
            return Ok(live.parts(pattern, now.map(|(_, at)| at)));
        }
        let mut parts = match cx.read_paint(&self.state.kept.read_only())? {
            Some(kept) if kept.0 == pattern => kept.1.clone(),
            _ => Vec::new(),
        };
        parts.extend(cx.read_paint(&self.take())?.parts(pattern, length, now));
        Ok(parts)
    }

    pub(in crate::app) fn metronome(&self, on: bool) {
        self.state.metronome.store(on, Ordering::Release);
    }

    fn with_loop<T>(&self, run: impl FnOnce(&Sequence) -> T) -> Option<T> {
        match &self.state.current.borrow().as_ref()?.source {
            Source::Pattern(_, _, sequence) => Some(run(sequence)),
            _ => None,
        }
    }

    pub(in crate::app) fn looping_pattern(&self) -> Option<PatternId> {
        self.with_loop(Sequence::id)
    }

    #[cfg(target_os = "linux")]
    pub(in crate::app) fn armed_midi_channel(
        &self,
    ) -> Option<perty_project::document::MidiChannelSelection> {
        self.with_loop(|s| {
            *s.frozen_channel
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
        })
        .flatten()
    }

    /// Starts recording over the running loop, once it sounds.
    pub(in crate::app) fn arm(&self, arm: capture::Arm) -> Result<(), RuntimeError> {
        #[cfg(target_os = "linux")]
        if let Some(press) = self.state.current.borrow().as_ref()
            && let Source::Pattern(id, _, sequence) = &press.source
        {
            let channel = self
                .state
                .snapshot
                .borrow()
                .document()
                .data()
                .instruments
                .iter()
                .find(|i| i.id == *id)
                .map(|i| i.performance.midi_channel);
            *sequence
                .frozen_channel
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = channel;
        }
        self.with_loop(|sequence| sequence.arm(arm))
            .unwrap_or(Ok(()))
            .map_err(|error| pert_ui::ApplicationError::new(error).into())
    }

    #[cfg(target_os = "linux")]
    pub(super) fn midi_lost(&self) {
        if self.taking() {
            self.with_loop(Sequence::midi_lost);
        }
    }
    pub(in crate::app) fn disarm(&self) {
        let _no_loop = self.with_loop(Sequence::disarm);
    }

    /// Clears what was shown while recording. The finished take replaces it.
    pub(in crate::app) fn recorded(&self) -> Result<(), RuntimeError> {
        let _no_loop = self.with_loop(Sequence::recorded);
        #[cfg(target_os = "linux")]
        self.coordinator.midi.resume();
        self.state.recording.set(None)?;
        self.state.take.set(Take::default())
    }

    /// Lets notes of a take sound with the loop of their pattern.
    pub(in crate::app) fn layer(
        &self,
        notes: Option<(PatternId, Vec<OverlayNote>)>,
    ) -> Result<(), RuntimeError> {
        let layer = notes.map(|(pattern, notes)| (pattern, Arc::new(notes)));
        self.state.layer.replace(layer);
        self.with_loop(|sequence| sequence.layer(self.layer_of(sequence.id())))
            .unwrap_or(Ok(()))
            .map_err(|error| pert_ui::ApplicationError::new(error).into())
    }

    pub(super) fn layer_of(&self, id: PatternId) -> Option<sequence::Layer> {
        let layer = self.state.layer.borrow();
        let (pattern, notes) = layer.as_ref()?;
        (*pattern == id).then(|| notes.clone())
    }

    /// Whether the next change of the notes contains those of the layer.
    pub(in crate::app) fn settle_layer(&self, pattern: PatternId, on: bool) {
        let _no_loop = self.with_loop(|sequence| {
            if sequence.id() == pattern {
                sequence.settle(on);
            }
        });
    }
}
