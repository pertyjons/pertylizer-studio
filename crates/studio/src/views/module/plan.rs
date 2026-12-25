//! Where fields go on a card, decided from what they are.
use super::field::{Field, Kind, Place, first_row};

/// Repeated fields sharing a row index, such as envelope segments or steps.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Table {
    pub title: String,
    pub columns: Vec<String>,
    /// The number shown on the first row.
    pub first: usize,
    /// One row per index, holding a field for each column.
    pub rows: Vec<Vec<Option<usize>>>,
}

/// One group of a card: indices into the field list, by the control they need.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Section {
    pub place: Place,
    /// Whether any field differs from its default.
    pub changed: bool,
    pub choices: Vec<usize>,
    pub numbers: Vec<usize>,
    pub switches: Vec<usize>,
    pub references: Vec<usize>,
    pub tables: Vec<Table>,
}

impl Section {
    /// An advanced group stays out of the way until it holds something.
    pub fn open(&self) -> bool {
        !self.place.advanced || self.changed
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Plan {
    pub columns: usize,
    pub sections: Vec<Section>,
}

/// Rows shown without opening the table's section.
pub(super) const OPEN_ROWS: usize = 8;

/// How many cells wide a card is. Wide enough to stay shorter than it is
/// broad, and never so narrow that a dropdown or a title is squeezed.
fn columns(numbers: usize) -> usize {
    match numbers {
        0..=2 => 2,
        3 | 6 => 3,
        _ => 4,
    }
}

pub(super) fn plan(fields: &[Field]) -> Plan {
    let mut plan = Plan::default();
    let mut groups: Vec<Place> = fields.iter().map(|field| field.place).collect();
    groups.sort_unstable();
    groups.dedup();
    for place in groups {
        let members: Vec<usize> = (0..fields.len())
            .filter(|index| fields[*index].place == place)
            .collect();
        plan.sections.push(section(place, fields, &members));
    }
    plan.columns = plan
        .sections
        .iter()
        .map(|section| {
            // A table needs room for its columns beside the row numbers.
            let tables = section.tables.iter().map(|t| t.columns.len().min(3) + 1);
            columns(section.numbers.len()).max(tables.max().unwrap_or(0))
        })
        .max()
        .unwrap_or(2);
    plan
}

fn section(place: Place, fields: &[Field], members: &[usize]) -> Section {
    let mut section = Section {
        place,
        changed: members
            .iter()
            .any(|index| fields[*index].value != fields[*index].reset),
        choices: Vec::new(),
        numbers: Vec::new(),
        switches: Vec::new(),
        references: Vec::new(),
        tables: Vec::new(),
    };
    let mut arrays: Vec<(&str, usize, Vec<&str>)> = Vec::new();
    for &index in members {
        let field = &fields[index];
        if let Some((array, row, column)) = field.cell() {
            if !arrays.iter().any(|(name, ..)| *name == array) {
                arrays.push((array, 0, Vec::new()));
            }
            for (_, length, columns) in arrays.iter_mut().filter(|(name, ..)| *name == array) {
                *length = (*length).max(row + 1);
                if !columns.contains(&column) {
                    columns.push(column);
                }
            }
            continue;
        }
        match field.kind {
            Kind::Choice { .. } => section.choices.push(index),
            Kind::Dial(_) | Kind::Step { .. } => section.numbers.push(index),
            Kind::Switch => section.switches.push(index),
            Kind::Reference(_) => section.references.push(index),
        }
    }
    // Parallel arrays of one length are columns of one table.
    let mut lengths: Vec<usize> = arrays.iter().map(|(_, length, _)| *length).collect();
    lengths.dedup();
    for length in lengths {
        let group: Vec<_> = arrays.iter().filter(|(_, n, _)| *n == length).collect();
        let addresses: Vec<(&str, &str)> = group
            .iter()
            .flat_map(|(array, _, columns)| columns.iter().map(move |column| (*array, *column)))
            .collect();
        let mut rows = vec![vec![None; addresses.len()]; length];
        let mut captions = vec![String::new(); addresses.len()];
        for &index in members {
            let field = &fields[index];
            if let Some((array, row, column)) = field.cell()
                && let Some(at) = addresses.iter().position(|a| *a == (array, column))
            {
                rows[row][at] = Some(index);
                captions[at].clone_from(&field.caption);
            }
        }
        section.tables.push(Table {
            title: match group.as_slice() {
                [("input_levels", ..)] => "Inputs".into(),
                [(array, ..)] => title(array),
                _ => "Steps".into(),
            },
            columns: captions,
            first: group.first().map_or(1, |(array, ..)| first_row(array)),
            rows,
        });
    }
    section
}

fn title(array: &str) -> String {
    let text = array.replace('_', " ");
    let mut chars = text.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_uppercase().collect::<String>() + chars.as_str()
    })
}
