//! Shows the pattern or the whole song. Both stay mounted, so each keeps its cursor.
use super::*;

pub(in crate::app::roll) struct Switch {
    pub pattern: Option<Element>,
    pub song: Option<Element>,
    pub shown: ReadSignal<bool>,
    pub song_shown: bool,
    pub inspector: inspector::Inspector,
    pub visits: Signal<u32>,
    pub seen: u32,
}

impl Component for Switch {
    fn retain_initial_children(&self) -> bool {
        true
    }
    fn take_children(&mut self) -> Vec<Element> {
        [self.pattern.take(), self.song.take()]
            .into_iter()
            .flatten()
            .collect()
    }
    fn update(&mut self, cx: &mut UpdateContext) -> Result<(), RuntimeError> {
        let shown = cx.read(&self.shown)?;
        let visits = cx.read(&self.visits.read_only())?;
        let cleared = std::mem::replace(&mut self.seen, visits) != visits;
        if self.song_shown && !shown && !cleared {
            // The panels let go of the song's notes first, so that the pattern does not
            // take them over when it is shown.
            cx.notifier().request();
        } else if self.song_shown != shown {
            self.song_shown = shown;
            cx.request_layout();
        }
        Ok(())
    }
    fn deliver_notifications(&mut self, _: &mut EventContext) -> Result<(), RuntimeError> {
        if self.song_shown && !self.shown.get()? {
            self.inspector.unmark()?;
            self.visits.set(self.visits.get()?.wrapping_add(1))?;
        }
        Ok(())
    }
    fn stacks_children(&self) -> bool {
        true
    }
    fn child_visible(&self, key: &str) -> bool {
        self.song_shown == (key == "song-viewport")
    }
    fn measure(&self, cx: &MeasureContext<'_>, space: Constraints) -> Result<Size, RuntimeError> {
        // Only the shown one is counted.
        cx.measure(0, space)
    }
    fn arrange(&self, cx: &mut ArrangeContext<'_>, size: Size) -> Result<(), RuntimeError> {
        for index in 0..cx.len() {
            cx.place(index, Rect::from_size(size))?;
        }
        Ok(())
    }
}
