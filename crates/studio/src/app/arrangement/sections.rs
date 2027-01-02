//! The named parts of the song, in a strip between the bar numbers and the tracks.
mod gesture;
mod list;
mod paint;
use super::*;
use crate::{app::playback::Controller, document::Error};
use pert_ui::MenuItem;
use perty_project::{
    authoring::operations::SectionDraft,
    transport::{SectionKind, SectionLength},
    values::ProjectColor,
};
use std::rc::Rc;

pub(super) use gesture::{Drag, Span, bar_at, reshaped};

/// Inspector takes a number, and the timeline draws every bar up to it.
pub(in crate::app) const SONG_BARS: u32 = 4096;

/// The key of the name in Inspector.
const NAME_FIELD: &str = "music-section-name";

const NEEDS: &str = "Sections need a track";

/// The height of the strip, which begins at [`START`].
pub(super) const STRIP: f32 = 22.;
const START: f32 = crate::components::interval::HEADER + looping::STRIP;

const KINDS: [(SectionKind, &str, [u8; 4]); 9] = [
    (SectionKind::Intro, "Intro", [84, 160, 196, 255]),
    (SectionKind::Verse, "Verse", [96, 168, 110, 255]),
    (SectionKind::PreChorus, "Pre-chorus", [190, 160, 72, 255]),
    (SectionKind::Chorus, "Chorus", [208, 112, 72, 255]),
    (SectionKind::Bridge, "Bridge", [150, 112, 196, 255]),
    (SectionKind::Break, "Break", [110, 124, 148, 255]),
    (SectionKind::Solo, "Solo", [200, 92, 140, 255]),
    (SectionKind::Outro, "Outro", [72, 140, 140, 255]),
    (SectionKind::Custom, "Custom", [140, 140, 140, 255]),
];

pub(in crate::app) fn kinds() -> impl Iterator<Item = (SectionKind, &'static str)> {
    KINDS.into_iter().map(|(kind, name, _)| (kind, name))
}

fn color(kind: SectionKind) -> ProjectColor {
    let found = KINDS.into_iter().find(|(entry, ..)| *entry == kind);
    ProjectColor::new(found.map_or([140, 140, 140, 255], |(.., color)| color))
}

/// Where a section starts and ends in the grid.
fn edges(section: &Section) -> (f64, f64) {
    let [start, end] = [section.start, section.end()].map(|at| column(at.as_u64()));
    (start, end)
}

/// Its own name, or else its type.
pub(in crate::app) fn title(section: &Section) -> &str {
    let kind = || kinds().find(|(kind, _)| *kind == section.kind);
    match section.name.as_str() {
        "" => kind().map_or("Section", |(_, name)| name),
        name => name,
    }
}

/// Another type brings its color, unless the section has one of its own.
pub(in crate::app) fn retyped(section: &Section, kind: SectionKind) -> SectionDraft {
    let own = section.color != color(section.kind);
    SectionDraft {
        kind,
        color: if own { section.color } else { color(kind) },
        ..section.into()
    }
}

pub(in crate::app) fn find(snapshot: &ProjectSnapshot, id: SectionId) -> Result<&Section, Error> {
    let mut sections = snapshot.document().data().transport.sections.iter();
    let found = sections.find(|section| section.id == id);
    found.ok_or_else(|| "Section removed".into())
}

/// How long a section is from `start` to `end`, if it has a place in a song.
fn length(bars: &SongBars, start: SongTick, end: SongTick) -> Result<SectionLength, Error> {
    if end > bars.bar(u64::from(SONG_BARS)).start {
        return Err(format!("Keep sections within {SONG_BARS} bars").into());
    }
    let ticks = end.as_u64().saturating_sub(start.as_u64());
    Ok(SectionLength::try_from(ticks)?)
}

/// The edit that gives a section this time, if no other section has a part of it.
pub(in crate::app) fn placed(
    snapshot: &ProjectSnapshot,
    id: SectionId,
    start: SongTick,
    end: SongTick,
) -> Result<Op, Error> {
    let transport = &snapshot.document().data().transport;
    let length = length(&transport.bars(), start, end)?;
    gesture::check_space(&transport.sections, id, start, end)?;
    let draft = SectionDraft {
        start,
        length,
        ..find(snapshot, id)?.into()
    };
    Ok(Op::SetSection { section: id, draft })
}

/// What the strip, its menu and the toolbar do with sections. Inspector knows which one
/// is chosen.
#[derive(Clone)]
pub(super) struct Sections {
    pub marks: marks::Marks,
    pub audition: Rc<Controller>,
    /// Whether the timeline scrolls along with the playhead.
    pub follow: Signal<bool>,
    /// The section that the timeline scrolls to.
    pub reveal: Signal<Option<SectionId>>,
}

impl Sections {
    /// Makes a section and chooses it.
    fn create(&self, start: SongTick, end: SongTick) -> Result<(), RuntimeError> {
        let ids = || -> BTreeSet<_> {
            let snapshot = self.marks.owner.borrow().core.snapshot();
            let sections = &snapshot.document().data().transport.sections;
            sections.iter().map(|section| section.id).collect()
        };
        let known = ids();
        let kind = if start == SongTick::new(0) {
            SectionKind::Intro
        } else {
            SectionKind::Verse
        };
        self.marks.apply(|snapshot| {
            let bars = snapshot.document().data().transport.bars();
            Ok(Op::CreateSection(SectionDraft {
                name: String::new(),
                kind,
                start,
                length: length(&bars, start, end)?,
                color: color(kind),
            }))
        })?;
        match ids().difference(&known).next() {
            Some(id) => self.marks.inspector.section(*id),
            None => Ok(()),
        }
    }

    /// Adds four bars after the last section and shows them.
    pub fn append(&self) -> Result<(), RuntimeError> {
        let snapshot = self.marks.owner.borrow().core.snapshot();
        // The strip is a part of the timeline, which needs both to be drawn.
        if edit::tracks(&snapshot).next().is_none() {
            return self.marks.message.set(NEEDS.into());
        }
        let transport = &snapshot.document().data().transport;
        let bars = transport.bars();
        let last = transport.sections.iter().map(Section::end).max();
        let last = last.unwrap_or(SongTick::new(0));
        let first = bars.first_from(last);
        self.create(first.start, bars.bar(first.index + 4).start)?;
        self.show()
    }

    /// Scrolls to the chosen section and stays there, also while the song plays.
    fn show(&self) -> Result<(), RuntimeError> {
        self.follow.set(false)?;
        self.reveal.set(self.chosen()?)
    }

    fn chosen(&self) -> Result<Option<SectionId>, RuntimeError> {
        self.marks.inspector.chosen_section()
    }

    pub fn remove(&self) -> Result<(), RuntimeError> {
        if let Some(id) = self.chosen()?
            && (self.marks).apply(|_| Ok(Op::Delete(DeleteEntity::Section(id))))?
        {
            self.marks.inspector.leave_mark()?;
        }
        Ok(())
    }

    /// Scrolls to the chosen section, and plays on from there if the song plays.
    pub fn go_to(&self) -> Result<(), RuntimeError> {
        let Some(id) = self.chosen()? else {
            return Ok(());
        };
        let snapshot = self.marks.owner.borrow().core.snapshot();
        let start = match find(&snapshot, id) {
            Ok(section) => section.start,
            Err(error) => return self.marks.message.set(Message::error(error)),
        };
        self.reveal.set(Some(id))?;
        if !self.audition.seek_song(start)? {
            let text = "Start arrangement playback to go to a section";
            self.marks.message.set(text.into())?;
        }
        Ok(())
    }

    /// Goes around in the chosen section.
    fn looped(&self) -> Result<(), RuntimeError> {
        if let Some(id) = self.chosen()? {
            self.marks.apply(|snapshot| {
                let section = find(snapshot, id)?;
                Ok(looping::around(section.start, section.end()))
            })?;
        }
        Ok(())
    }

    /// Opens Inspector at the name of the chosen section.
    pub fn rename(&self, cx: &EventContext) -> Result<(), RuntimeError> {
        let Some(id) = self.chosen()? else {
            return Ok(());
        };
        let page = format!("section-inspector-{}", id.as_u64());
        self.marks.edit_field(cx, page, NAME_FIELD)
    }

    /// The menu of the chosen section.
    pub fn menu(&self) -> Vec<MenuItem> {
        let of = |run: fn(&Self) -> Result<(), RuntimeError>| {
            let sections = self.clone();
            move |_: &mut EventContext| run(&sections)
        };
        let named = self.clone();
        let types = kinds().map(|(kind, name)| {
            let sections = self.clone();
            MenuItem::new(name, name, move |_| {
                if let Some(section) = sections.chosen()? {
                    sections.marks.apply(|snapshot| {
                        let draft = retyped(find(snapshot, section)?, kind);
                        Ok(Op::SetSection { section, draft })
                    })?;
                }
                Ok(())
            })
        });
        vec![
            MenuItem::new("go-to-section", "Go to", of(Self::go_to)),
            MenuItem::new("rename-section", "Rename…", move |cx| named.rename(cx)),
            MenuItem::submenu("section-type", "Type", types.collect()),
            MenuItem::new("loop-section", "Loop section", of(Self::looped)),
            MenuItem::separator(),
            MenuItem::new("remove-section", "Remove section", of(Self::remove)),
        ]
    }
}

#[cfg(test)]
mod tests;
