//! Arrange a field plan into groups and tables around custom editors.
use super::*;
fn table(parts: &[Part], table: &plan::Table) -> Result<Element, Error> {
    let mut children = vec![Label::new(String::new()).key("corner")];
    for (index, caption) in table.columns.iter().enumerate() {
        children.push(
            Label::new(caption.clone())
                .style(pert_ui::TextStyle::Caption)
                .key(format!("column-{index}")),
        );
    }
    for (number, row) in table.rows.iter().enumerate() {
        children.push(
            Label::new((number + table.first).to_string())
                .style(pert_ui::TextStyle::Caption)
                .key(format!("row-{number}")),
        );
        for (column, index) in row.iter().enumerate() {
            let cell = index.and_then(|index| parts.get(index)).map(|part| {
                let unit = part.readout.unit.to_string();
                let mut items = vec![part.compact("")];
                if !unit.is_empty() {
                    items.push(
                        Label::new(unit)
                            .style(pert_ui::TextStyle::Caption)
                            .key("unit"),
                    );
                }
                Tooltip::new(Row::new(items).gap(2).key("cell"), part.hint.clone())
                    .key(part.key.clone())
            });
            children.push(cell.unwrap_or_else(|| {
                Label::new(String::new()).key(format!("empty-{number}-{column}"))
            }));
        }
    }
    let tracks = vec![Track::CONTENT; table.columns.len() + 1];
    Ok(Collapsible::new(
        format!("{} ({})", table.title, table.rows.len()),
        Grid::new(tracks, children)?.gap(6).key("rows"),
    )
    .expanded(table.rows.len() <= plan::OPEN_ROWS)
    .persist(false)
    .key(format!(
        "table-{}",
        table.title.to_lowercase().replace(' ', "-")
    )))
}

/// One group's controls. Every group shares the plan's columns.
fn group_content(
    parts: &[Part],
    section: &Section,
    columns: usize,
    cell: ColumnMinimum,
    links: Option<&Links>,
    shown: &Shown<'_>,
) -> Result<Vec<Element>, Error> {
    let visible = |index: &usize| {
        parts
            .get(*index)
            .is_some_and(|part| !shown.hides(&part.name))
    };
    let section = &Section {
        place: section.place,
        changed: section.changed,
        choices: section.choices.iter().copied().filter(visible).collect(),
        numbers: section.numbers.iter().copied().filter(visible).collect(),
        switches: section.switches.iter().copied().filter(visible).collect(),
        references: section.references.iter().copied().filter(visible).collect(),
        tables: Vec::new(),
    };
    let at = |indices: &[usize]| -> Vec<Element> {
        indices
            .iter()
            .filter_map(|index| parts.get(*index))
            .map(|part| part.cell(links))
            .collect()
    };
    let mut content = Vec::new();
    let wide = if columns >= 4 { 2 } else { columns };
    for (key, span, indices) in [
        ("choices", wide, &section.choices),
        ("numbers", 1, &section.numbers),
        ("switches", wide, &section.switches),
    ] {
        if !indices.is_empty() {
            let count = std::num::NonZeroU16::new(u16::try_from(columns)?).ok_or("no columns")?;
            let span = std::num::NonZeroU16::new(u16::try_from(span)?).ok_or("no span")?;
            let cells = at(indices)
                .into_iter()
                .map(|element| element.with_column_span(span));
            content.push(
                Grid::equal(count, cell, cells)?
                    .row_gap(crate::views::module::cell::ROW_GAP)
                    .column_gap(0)
                    .key(key),
            );
        }
    }
    for index in &section.references {
        if let Some(part) = parts.get(*index) {
            content.push(
                Row::new([
                    Label::new(part.caption.clone())
                        .style(pert_ui::TextStyle::Caption)
                        .key("caption"),
                    part.cell(None),
                ])
                .gap(4)
                .key(format!("reference-{}", part.key)),
            );
        }
    }
    // A table stays while any of its fields is not shown by an editor.
    for rows in shown
        .section
        .tables
        .iter()
        .filter(|table| table.rows.iter().flatten().flatten().any(&visible))
    {
        content.push(table(parts, rows)?);
    }
    Ok(content)
}

/// Which of a card's fields an editor draws instead, and the editors each
/// group opens with.
struct Shown<'a> {
    section: &'a Section,
    hidden: &'a [fn(&str) -> bool],
}

impl Shown<'_> {
    fn hides(&self, name: &str) -> bool {
        self.hidden.iter().any(|hides| hides(name))
    }
}

/// A card's groups. A titled group has a heading, and an advanced one folds.
pub(super) fn sections(
    parts: &[Part],
    plan: &Plan,
    links: Option<&Links>,
    prefix: &str,
    hidden: &[fn(&str) -> bool],
    mut editors: Vec<(usize, Element)>,
    cell: ColumnMinimum,
) -> Result<Vec<Element>, Error> {
    let mut shown = Vec::new();
    for (index, section) in plan.sections.iter().enumerate() {
        let key = format!("{prefix}group-{}", section.place.group);
        let mut content: Vec<Element> = Vec::new();
        while let Some(at) = editors.iter().position(|(group, _)| *group == index) {
            content.push(editors.remove(at).1);
        }
        let fields = Shown { section, hidden };
        content.extend(group_content(
            parts,
            section,
            plan.columns,
            cell,
            links,
            &fields,
        )?);
        if section.place.advanced {
            shown.push(
                Collapsible::new(
                    section.place.title,
                    Column::new(content).gap(6).key("fields"),
                )
                .expanded(section.open())
                .persist(false)
                .key(key),
            );
            continue;
        }
        let mut items = Vec::new();
        if !section.place.title.is_empty() {
            items.push(
                Label::new(section.place.title)
                    .style(pert_ui::TextStyle::Caption)
                    .color_role(pert_ui::ColorRole::Muted)
                    .key("heading"),
            );
        }
        items.push(Column::new(content).gap(6).key("fields"));
        shown.push(Column::new(items).gap(2).key(key));
    }
    Ok(shown)
}

/// Whether a field is one of a section's.
pub(super) fn holds(section: &Section, index: usize) -> bool {
    [
        &section.choices,
        &section.numbers,
        &section.switches,
        &section.references,
    ]
    .iter()
    .any(|indices| indices.contains(&index))
        || section
            .tables
            .iter()
            .any(|table| table.rows.iter().flatten().flatten().any(|i| *i == index))
}
