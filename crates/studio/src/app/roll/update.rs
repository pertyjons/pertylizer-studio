//! Follows the document, zoom and selection.
use super::*;

impl Roll {
    pub(super) fn follow_inputs(&mut self, cx: &mut UpdateContext) -> Result<(), RuntimeError> {
        let revision = cx.read(&self.revision)?;
        let selected = cx.read(&self.selected)?;
        let wide = cx.read(&self.options.wide)?;
        let poly = cx.read(&self.options.poly)?;
        let snap = cx.read(&self.options.snap)?;
        let lane = cx.read(&self.options.velocities)?;
        let ghosts = cx.read(&self.options.ghosts)?;
        let settings = &self.inspector.ghosts;
        let source = cx.read(&settings.source.read_only())?;
        let color = cx.read(&settings.color.read_only())?;
        let opacity = u8::try_from(cx.read(&settings.opacity.read_only())?)
            .map_err(pert_ui::ApplicationError::new)?;
        let reference = cx.read(&self.options.reference)?;
        let tracker = cx.read(&self.options.tracker.enabled.read_only())?;
        let spacing = cx.read(&self.options.tracker.spacing.read_only())?;
        let column_mode = self.options.tracker.column_mode(cx)?;
        let hex = cx.read(&self.options.tracker.hex.read_only())?;
        self.tracker.hex = hex;
        let show_map = cx.read_paint(&self.options.tracker.map.read_only())?;
        if std::mem::replace(&mut self.tracker.show_map, show_map) != show_map {
            self.tracker.reveal_column();
        }
        self.grid.corner_map = show_map;
        let switched = self.tracker.enabled != tracker;
        self.tracker.enabled = tracker;
        self.tracker.update_scroll(cx)?;
        self.playback(cx, selected, reference)?;
        let selection = cx.read(&self.inspector.selection.read_only())?;
        if self.drag.is_none()
            && self.band.is_none()
            && self.level.is_none()
            && let Ok(bar) = &self.bar
            && selected == Some(bar.id)
        {
            let ids = selection
                .as_ref()
                .filter(|(pattern, _)| *pattern == bar.id)
                .map(|(_, ids)| ids.as_ref());
            if ids.map_or(!self.marked.is_empty(), |ids| ids != &self.marked) {
                self.marked = ids.cloned().unwrap_or_default();
                if tracker {
                    self.tracker.select(bar, &self.marked);
                }
                if let Some((_, tone)) = bar.notes.iter().find(|(id, _)| self.marked.contains(id)) {
                    self.grid.reveal(step(tone.start))?;
                    if self.high != HIGH {
                        self.center.set(Some(usize::from(
                            self.high
                                .as_u8()
                                .saturating_sub(tone.pitch.as_u8())
                                .saturating_sub(6),
                        )));
                    }
                }
                cx.notifier().request();
                cx.request_layout();
            }
        }
        let draft = self.read_draft(cx, revision, selected, poly)?;
        let inputs = Inputs {
            tracker,
            spacing,
            column_mode,
            hex,
            draft: draft.clone(),
            revision,
            selected,
            wide,
            poly,
            snap,
            lane,
            ghosts,
            source,
            color,
            opacity,
            reference,
        };
        if self.cache.as_ref() == Some(&inputs) {
            return Ok(());
        }
        self.cache = Some(inputs);
        self.snap = snap;
        self.lane = lane || draft.as_ref().is_some_and(|d| d.velocity);
        let changed_pattern = self.bar.as_ref().ok().map(|b| b.id) != selected;
        if changed_pattern {
            self.marked.clear();
            cx.notifier().request();
        }
        let mut cancel = self.tracker.pulling()
            || switched
            || changed_pattern
            || self.band.is_some()
            || self
                .drag
                .as_ref()
                .is_some_and(|d| d.revision != revision || Some(d.pattern) != selected)
            || self
                .level
                .is_some_and(|drag| drag.revision != revision || !lane);
        self.bar = selected
            .ok_or("Choose a pattern or use Patterns → New bar")
            .and_then(|id| Bar::grid(&self.owner.borrow().core.snapshot(), id));
        self.ghosts.clear();
        self.hits = Default::default();
        self.originals.clear();
        if let Ok(bar) = &mut self.bar {
            bar.poly |= poly;
            if ghosts {
                let snapshot = self.owner.borrow().core.snapshot();
                match source {
                    None => self.ghosts = controls::ghosts(&snapshot, bar, reference),
                    Some(id) if id != bar.id => {
                        if let Ok(other) = Bar::grid(&snapshot, id) {
                            self.ghosts.extend(
                                other
                                    .notes
                                    .into_iter()
                                    .map(|(_, n)| n)
                                    .take_while(|n| n.start.as_u64() < bar.length.as_u64())
                                    .take(controls::MAX_GHOSTS)
                                    .map(|n| Tone {
                                        length: TickSpan::new(
                                            n.length
                                                .as_u64()
                                                .min(bar.length.as_u64() - n.start.as_u64()),
                                        ),
                                        ..n
                                    }),
                            );
                        }
                    }
                    Some(_) => {}
                }
            }
            if let Some(draft) = &draft {
                draft.render(bar, &mut self.originals);
            }
            for &(id, tone) in bar.notes.iter().filter(|_| !tracker) {
                if let Ok(note) = bar.note(id)
                    && let Some(ornament) = &note.ornament
                {
                    self.hits.add(ornament, tone, bar.length);
                }
            }
            if tracker {
                self.tracker.refresh(
                    bar,
                    spacing,
                    column_mode,
                    changed_pattern,
                    switched,
                    &self.marked,
                );
            }
            let full = wide
                || bar
                    .notes
                    .iter()
                    .map(|(_, tone)| tone.pitch)
                    .chain(self.hits.heard.iter().map(|tone| tone.pitch))
                    .chain(self.hits.early.iter().copied())
                    .any(|pitch| !(LOW..=HIGH).contains(&pitch));
            let high = if full {
                MidiNote::new(127).map_err(pert_ui::ApplicationError::new)?
            } else {
                HIGH
            };
            let range_changed = self.high != high;
            if range_changed {
                self.high = high;
                self.low = if full {
                    MidiNote::new(0).map_err(pert_ui::ApplicationError::new)?
                } else {
                    LOW
                };
                cancel = true;
            }
            if range_changed || draft.is_some() && full {
                let pitch = bar
                    .notes
                    .iter()
                    .find(|(id, _)| self.marked.contains(id))
                    .or_else(|| bar.notes.first())
                    .map_or(LOW, |(_, n)| n.pitch);
                self.center.set(Some(usize::from(
                    high.as_u8().saturating_sub(pitch.as_u8()).saturating_sub(6),
                )));
            }
        }
        if !tracker || self.bar.is_err() {
            self.tracker.drop_lane();
        }
        if self.tracker.lane_news() {
            cx.notifier().request();
        }
        cx.request_layout();
        if cancel || self.bar.is_err() {
            // UpdateContext releases capture without calling our input hooks.
            self.input_reset();
            cx.cancel_input();
        }
        let count = self.marked.len();
        self.marked.retain(|id| {
            self.bar
                .as_ref()
                .is_ok_and(|b| b.notes.iter().any(|(n, _)| n == id))
        });
        if count != self.marked.len() {
            cx.notifier().request();
        }
        Ok(())
    }
}
