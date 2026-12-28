//! A pattern's lanes by rows of time, as the Tracker reads and types them.
use super::{
    targets::{Scale, digits, through},
    *,
};
use std::ops::{Range, RangeInclusive};

const SEVERAL: &str =
    "This row has several points. Choose shorter Rows, or press Enter to open the lane";
/// Characters of a name in the head of a column.
const NAME: usize = 11;

pub(in crate::app) struct RowLane {
    pub id: AutomationLaneId,
    /// The parameter with its module or mix.
    pub name: String,
    /// The same for the head of a narrow column.
    pub short: String,
    scale: Scale,
    owner: Owner,
    lane: Lane,
    /// Where the pattern ends.
    end: TickSpan,
}

/// What a lane has in one row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::app) enum Cell {
    /// Before the first point nothing changes.
    Blank,
    /// The value that the line passes at the start of the row.
    Between(String),
    /// One point, and how long after the start of the row it comes.
    Point(String, TickSpan),
    Points(usize),
}

/// The points of some rows, by their time from the start of each row.
#[derive(Clone)]
pub(in crate::app) struct CopiedRows {
    rows: Vec<Vec<Knot>>,
    stepped: bool,
}

/// The rows that an edit changes, and how long each is.
#[derive(Clone, Debug)]
pub(in crate::app) struct Rows {
    pub range: RangeInclusive<u64>,
    pub step: TickSpan,
}

impl Rows {
    fn start(&self, row: u64) -> TickSpan {
        TickSpan::new(row.saturating_mul(self.step.as_u64()))
    }
    fn len(&self) -> usize {
        self.range.clone().count()
    }
}

/// How many rows, for a message.
pub(in crate::app) fn rows(count: usize) -> String {
    match count {
        1 => "1 row".to_owned(),
        many => format!("{many} rows"),
    }
}

type Edit = Result<Option<Op>, Error>;

impl RowLane {
    /// The lanes of a pattern, in their order.
    pub fn of(snapshot: &ProjectSnapshot, pattern: PatternId) -> Result<Vec<Self>, Error> {
        let owner = Owner::Pattern(pattern);
        let data = snapshot.document().data();
        let lanes = owner.lanes(data).ok_or("Pattern removed")?;
        if lanes.is_empty() {
            return Ok(Vec::new());
        }
        let length = (data.patterns.iter())
            .find(|entry| entry.id == pattern)
            .ok_or("Pattern removed")?
            .length;
        let sections = targets::sections(snapshot, owner)?;
        let mut read = Vec::new();
        for lane in lanes {
            let name = targets::name(snapshot, owner, &sections, &lane.target);
            read.push(Self {
                id: lane.id,
                short: String::new(),
                name,
                scale: targets::scale(snapshot, owner, &sections, &lane)?,
                owner,
                lane,
                end: TickSpan::new(length.as_u64()),
            });
        }
        let names: Vec<_> = read.iter().map(|lane| lane.name.clone()).collect();
        for lane in &mut read {
            lane.short = short(&lane.name, &names);
        }
        Ok(read)
    }

    /// Where a row ends. The last one can be short, and a point on the very end of the
    /// pattern is in no row.
    fn row_end(&self, from: TickSpan, step: TickSpan) -> TickSpan {
        TickSpan::new(from.as_u64().saturating_add(step.as_u64())).min(self.end)
    }

    /// Those of `points` that are in the row.
    fn within(&self, points: &[Knot], from: TickSpan, step: TickSpan) -> Range<usize> {
        let to = self.row_end(from, step).max(from);
        points.partition_point(|point| point.at < from)
            ..points.partition_point(|point| point.at < to)
    }

    fn number(&self, level: f32) -> String {
        let Some((low, high, unit)) = self.scale.range() else {
            return self.scale.text(level);
        };
        let value = format!("{:.1}", low + f64::from(level) * (high - low));
        let short = value.strip_suffix(".0").unwrap_or(&value);
        let unit = if unit == "%" { unit } else { "" };
        format!("{}{unit}", digits(short.to_owned()))
    }

    pub fn cell(&self, row: u64, step: TickSpan) -> Cell {
        let points = &self.lane.points;
        let at = TickSpan::new(row.saturating_mul(step.as_u64()));
        let within = self.within(points, at, step);
        match points.get(within.clone()) {
            Some([point]) => {
                let after = TickSpan::new(point.at.as_u64() - at.as_u64());
                return Cell::Point(self.number(shape::level(point)), after);
            }
            Some([]) | None => {}
            Some(several) => return Cell::Points(several.len()),
        }
        let Some(before) = (within.start.checked_sub(1)).and_then(|index| points.get(index)) else {
            return Cell::Blank;
        };
        let level = match points.get(within.start) {
            Some(next) => {
                let from = before.at.as_u64();
                let whole = (next.at.as_u64() - from) as f64;
                let level = shape::value(before, next, (at.as_u64() - from) as f64 / whole);
                if self.scale.stepped() {
                    level.round()
                } else {
                    level
                }
            }
            None => shape::level(before),
        };
        Cell::Between(self.number(level))
    }

    /// When each point comes, for the overview.
    pub fn times(&self) -> impl Iterator<Item = u64> + '_ {
        (self.lane.points.iter())
            .filter(|point| point.at <= self.end)
            .map(|point| point.at.as_u64())
    }

    /// What can be typed, for the status line.
    pub fn help(&self) -> String {
        match self.scale.range() {
            Some((low, high, _)) => format!("Type {low} to {high} and Enter"),
            None => format!(
                "Type 0 for {} or 1 for {}",
                self.scale.text(0.),
                self.scale.text(1.)
            ),
        }
    }

    /// Whether a value can start with a minus sign.
    pub fn signed(&self) -> bool {
        self.scale.range().is_some_and(|(low, ..)| low < 0.)
    }

    pub fn stepped(&self) -> bool {
        self.scale.stepped()
    }

    fn save(&self, points: &[Knot]) -> Edit {
        if points == self.lane.points {
            return Ok(None);
        }
        self.owner.update(&self.lane, points).map(Some)
    }

    /// Gives the point of each row the typed value, or the row a point at its start.
    pub fn typed(&self, rows: &Rows, text: &str) -> Edit {
        let value: f64 = text.parse().map_err(|_| self.help())?;
        let (low, high, _) = self.scale.range().unwrap_or((0., 1., ""));
        if !(low..=high).contains(&value) || self.stepped() && value.fract() != 0. {
            return Err(self.help().into());
        }
        let value = self.scale.value(through(value, (low, high)))?;
        let mut points = self.lane.points.clone();
        for row in rows.range.clone() {
            let at = rows.start(row);
            let within = self.within(&points, at, rows.step);
            match points.get_mut(within.clone()) {
                Some([point]) => point.value = value,
                Some([]) | None => {
                    let curve = lane::shape_after(&points[..within.start], self.stepped());
                    points.insert(within.start, Knot { at, value, curve });
                }
                Some(_) => return Err(SEVERAL.into()),
            }
        }
        self.save(&points)
    }

    /// Moves the points of the rows by a hundredth of the range, or turns switches.
    pub fn step(&self, rows: &Rows, up: bool) -> Edit {
        let mut points = self.lane.points.clone();
        let mut any = false;
        for row in rows.range.clone() {
            let within = self.within(&points, rows.start(row), rows.step);
            match points.get_mut(within) {
                Some([point]) => {
                    let level = shape::level(point);
                    point.value = self.scale.value(match (self.stepped(), up) {
                        (true, true) => 1.,
                        (true, false) => 0.,
                        (false, true) => level + 0.01,
                        (false, false) => level - 0.01,
                    })?;
                    any = true;
                }
                Some([]) | None => {}
                Some(_) => return Err(SEVERAL.into()),
            }
        }
        if !any {
            return Err("There is no point here. Type a value to add one".into());
        }
        self.save(&points)
    }

    pub fn clear(&self, rows: &Rows) -> Edit {
        let mut gone = Vec::new();
        for row in rows.range.clone() {
            let within = self.within(&self.lane.points, rows.start(row), rows.step);
            if within.len() > 1 {
                return Err(SEVERAL.into());
            }
            gone.extend(within);
        }
        let mut points = self.lane.points.clone();
        // From the end, so that the others keep their places.
        for index in gone.into_iter().rev() {
            points.remove(index);
        }
        self.save(&points)
    }

    pub fn copy(&self, rows: &Rows) -> CopiedRows {
        let read = rows.range.clone().map(|row| {
            let start = rows.start(row);
            let points = &self.lane.points;
            let points = points.get(self.within(points, start, rows.step));
            let points = points.unwrap_or_default().iter().map(|point| Knot {
                at: TickSpan::new(point.at.as_u64() - start.as_u64()),
                ..*point
            });
            points.collect()
        });
        CopiedRows {
            rows: read.collect(),
            stepped: self.stepped(),
        }
    }

    /// Replaces rows with the copied ones, from the first of `rows`. One copied row fills
    /// them all. Several stay inside them if they are a `block`. Gives the number of
    /// rows that were replaced.
    pub fn paste(
        &self,
        copied: &CopiedRows,
        rows: &Rows,
        block: bool,
    ) -> Result<(Option<Op>, usize), Error> {
        if self.stepped() && !copied.stepped {
            return Err(clipboard::SWITCH.into());
        }
        let count = match copied.rows.len() {
            1 => rows.len(),
            many if block => many.min(rows.len()),
            many => many,
        };
        let from = rows.start(*rows.range.start());
        let mut fresh = Vec::new();
        let mut to = from;
        let mut replaced = 0;
        for (row, points) in (*rows.range.start()..)
            .zip(copied.rows.iter().cycle())
            .take(count)
        {
            let start = rows.start(row);
            for point in points {
                let at = TickSpan::new(start.as_u64().saturating_add(point.at.as_u64()));
                if point.at >= rows.step {
                    return Err("A copied point does not fit in these shorter rows".into());
                }
                if at >= self.end {
                    return Err("The copied rows go on after the end of the pattern".into());
                }
                fresh.push(Knot { at, ..*point });
            }
            // Empty rows after the end have nothing to replace.
            if start < self.end {
                to = self.row_end(start, rows.step);
                replaced += 1;
            }
        }
        let mut points = self.lane.points.clone();
        points.retain(|point| point.at < from || point.at >= to);
        points.extend(fresh);
        points.sort_by_key(|point| point.at);
        Ok((self.save(&points)?, replaced))
    }
}

/// The parameter alone, with the initials of its module when another lane reads the same.
fn short(name: &str, names: &[String]) -> String {
    let last = |name: &str| {
        let label = name.rsplit(" → ").next().unwrap_or(name);
        label.to_owned()
    };
    let label = last(name);
    let same = names.iter().filter(|other| last(other) == label).count();
    let label = match name.rsplit_once(" → ") {
        Some((section, _)) if same > 1 => {
            let initials = section.split_whitespace().filter_map(|word| {
                let first = word.chars().next().filter(|c| c.is_alphanumeric())?;
                // A number is kept whole.
                Some(if first.is_ascii_digit() {
                    word.to_owned()
                } else {
                    first.to_string()
                })
            });
            format!("{} {label}", initials.collect::<String>())
        }
        _ => label,
    };
    if label.chars().count() <= NAME {
        return label;
    }
    let start: String = label.chars().take(NAME - 1).collect();
    format!("{}…", start.trim_end())
}

#[cfg(test)]
mod tests;
