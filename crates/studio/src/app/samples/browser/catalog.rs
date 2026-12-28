use super::*;
use pert_ui::{Choice, Select};
use perty_project::assets::PcmShape;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Order {
    Project,
    Name,
    Duration,
    Rate,
    Usage,
}

#[derive(Clone, PartialEq)]
pub(super) struct Entry {
    pub(super) item: Item,
    pub(super) name: String,
    search: String,
    shape: Option<PcmShape>,
    uses: usize,
}

impl Entry {
    fn matches(&self, query: &str) -> bool {
        let mut words = query.split_whitespace().peekable();
        while let Some(word) = words.next() {
            if let (Some(shape), Ok(number)) = (self.shape, word.parse::<u32>()) {
                let value = match words.peek() {
                    Some(&"ch") => Some(shape.channels().as_u32()),
                    Some(&"hz") => Some(shape.rate().as_device_rate().as_u32()),
                    _ => None,
                };
                if let Some(value) = value {
                    if value != number {
                        return false;
                    }
                    words.next();
                    continue;
                }
            }
            if !self.search.contains(word) {
                return false;
            }
        }
        true
    }

    pub(super) fn map(map: &SampleMap) -> Self {
        Self {
            item: Item::Map(map.id()),
            name: map.name().to_owned(),
            search: map.name().to_lowercase(),
            shape: None,
            uses: map.zones().len(),
        }
    }

    fn duration(&self) -> f64 {
        self.shape.map_or(0., duration)
    }
}

pub(in crate::app::samples) fn duration(shape: PcmShape) -> f64 {
    shape.frames().as_u64() as f64 / shape.rate().as_device_rate().as_f64()
}

pub(super) fn samples(snap: &ProjectSnapshot) -> Result<Vec<Entry>, Error> {
    let data = &snap.document().data().sampling;
    let mut usage = std::collections::HashMap::new();
    for map in data.maps() {
        for zone in map.zones() {
            let ids = usage.entry(zone.sample()).or_insert_with(Vec::new);
            if ids.last() != Some(&map.id()) {
                ids.push(map.id());
            }
        }
    }
    data.samples()
        .iter()
        .map(|s| {
            let shape = asset(snap, s)?.pcm_shape().ok_or("Missing PCM")?;
            let uses = usage.get(&s.id()).map_or(0, Vec::len);
            let rate = shape.rate().as_device_rate().as_u32();
            let channels = shape.channels().as_u32();
            let state = if uses == 0 { "unmapped" } else { "in map" };
            let looping = if s.defaults().loop_region().is_some() {
                "loop"
            } else {
                "one shot"
            };
            Ok(Entry {
                item: Item::Sample(s.id()),
                name: s.name().to_owned(),
                search: format!("{} {rate} Hz {channels} ch {state} {looping}", s.name())
                    .to_lowercase(),
                shape: Some(shape),
                uses,
            })
        })
        .collect()
}

impl Rows {
    pub(super) fn filtered(all: &[Entry], query: &str, order: Order) -> Vec<Entry> {
        let query = query.to_lowercase();
        let mut entries: Vec<_> = all.iter().filter(|e| e.matches(&query)).cloned().collect();
        match order {
            Order::Project => {}
            Order::Name => entries.sort_by_cached_key(|e| e.name.to_lowercase()),
            Order::Duration => entries.sort_by(|a, b| b.duration().total_cmp(&a.duration())),
            Order::Rate => entries.sort_by_key(|e| {
                std::cmp::Reverse(e.shape.map(|s| s.rate().as_device_rate().as_u32()))
            }),
            Order::Usage => entries.sort_by_key(|e| std::cmp::Reverse(e.uses)),
        }
        entries
    }
}

impl Entries {
    pub(super) fn controls(&self, ui: &Runtime, prefix: &str) -> Result<Element, Error> {
        let mut choices = vec![
            Choice::new(Order::Project, "Project"),
            Choice::new(Order::Name, "Name A–Z"),
        ];
        let hint = if prefix == "sample" {
            choices.extend([
                Choice::new(Order::Duration, "Length ↓"),
                Choice::new(Order::Rate, "Rate ↓"),
                Choice::new(Order::Usage, "Most maps"),
            ]);
            "Search"
        } else {
            choices.push(Choice::new(Order::Usage, "Most zones"));
            "Search"
        };
        let sort = Select::new(ui, self.order.clone(), choices)?;
        Ok(pert_ui::Grid::new(
            [
                pert_ui::Track::weighted(1.)?,
                pert_ui::Track::fixed(106.into()),
            ],
            [
                named(
                    hint,
                    TextField::new(self.query.clone())
                        .placeholder(hint)
                        .key(format!("{prefix}-search")),
                ),
                toolbar::explained(
                    &format!("{prefix}-sort"),
                    pert_ui::Field::new(sort.key("choice"))
                        .label("Sort order")
                        .hide_label(),
                    "Sort the list without changing the project",
                ),
            ],
        )?
        .align(pert_ui::Align::Stretch)
        .key(format!("{prefix}-filters")))
    }
}
