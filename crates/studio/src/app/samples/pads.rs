//! Map display controls and 4 × 4 bank geometry.
use super::*;
use audition::Cursor;
use pert_ui::{Choice, InlineSelect, KeyCode};

pub(super) fn bank(key: MidiNote) -> u8 {
    key.as_u8() & 0xf0
}
pub(super) fn step(key: MidiNote, code: KeyCode) -> Option<MidiNote> {
    let n = key.as_u8();
    let delta = match code {
        KeyCode::ArrowLeft if n % 4 > 0 => -1,
        KeyCode::ArrowRight if n % 4 < 3 => 1,
        KeyCode::ArrowUp if n % 16 < 12 => 4,
        KeyCode::ArrowDown if n % 16 >= 4 => -4,
        KeyCode::PageUp => 16,
        KeyCode::PageDown => -16,
        _ => return None,
    };
    MidiNote::new(n.checked_add_signed(delta)?).ok()
}

impl Editor {
    pub(super) fn map_view(
        self: &Rc<Self>,
        ui: &Runtime,
        snap: &ProjectSnapshot,
        map: &SampleMap,
        cursor: Cursor,
    ) -> Result<Element, Error> {
        let switch = InlineSelect::new(
            ui,
            cursor.pads.clone(),
            [
                Choice::new(false, "Key Map"),
                Choice::new(true, "Drum Pads"),
            ],
        )?
        .key("map-view");
        let arrow = |name, icon, label, code| -> Result<Element, Error> {
            let c = cursor.clone();
            let enabled = c.note.read_only().map(move |s| {
                s.parse()
                    .ok()
                    .and_then(|n| MidiNote::new(n).ok())
                    .and_then(|k| step(k, code))
                    .is_some()
            })?;
            Ok(toolbar::action(
                name,
                icon,
                label,
                label,
                enabled,
                self.run(move |e, s| {
                    let key = step(fields::key(&c.note)?, code).ok_or("Bank boundary")?;
                    c.choose(e, s, key, false)
                }),
            ))
        };
        let text = cursor.note.read_only().map(|s| {
            s.parse()
                .ok()
                .and_then(|n| MidiNote::new(n).ok())
                .map_or_else(
                    || "Invalid key".into(),
                    |k| {
                        let low = bank(k);
                        format!("{low}–{}  ·  {}", low + 15, k.as_u8())
                    },
                )
        })?;
        let controls = toolbar::Tools::default()
            .essential([switch])
            .group([
                arrow(
                    "bank-prev",
                    Icon::ChevronLeft,
                    "Previous bank",
                    KeyCode::PageDown,
                )?,
                Label::new(text).key("map-bank"),
                arrow(
                    "bank-next",
                    Icon::ChevronRight,
                    "Next bank",
                    KeyCode::PageUp,
                )?,
            ])
            .build(ui, "map-tools")?;
        Ok(RegionLayout::new()
            .fixed()
            .top(controls)
            .center(chart::map(
                self.clone(),
                snap.clone(),
                map,
                self.selection.get().zone,
                cursor,
            ))
            .key("map-content"))
    }
}

impl Cursor {
    pub(super) fn choose(
        &self,
        e: &Editor,
        snap: &ProjectSnapshot,
        key: MidiNote,
        play: bool,
    ) -> Result<(), Error> {
        let map = snap
            .document()
            .data()
            .sampling
            .maps()
            .iter()
            .find(|m| m.id() == self.id)
            .ok_or("Map removed")?;
        e.check_draft()?;
        self.note.set(key.as_u8().to_string())?;
        let hit = self.hit(snap, key)?;
        let zone = map.select_zone(hit.pitch, hit.strength).map(|z| z.id());
        e.selection.set(Selection {
            zone,
            empty_hit: zone.is_none(),
            ..e.selection.get()
        });
        if play {
            self.play(e, snap)?;
        }
        Ok(())
    }
}
