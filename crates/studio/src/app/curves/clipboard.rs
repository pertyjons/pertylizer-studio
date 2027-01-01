//! The points of a lane, copied for another lane in this panel or the other one.
use super::*;

pub(super) const SWITCH: &str = "A switch only takes points from another switch";

#[derive(Clone, Debug, PartialEq)]
pub(in crate::app) struct Copied {
    points: Vec<Knot>,
    /// They came from a switch, which has no values between its two states.
    stepped: bool,
}

impl Copied {
    pub(super) fn new(points: &[Knot], stepped: bool) -> Self {
        Self {
            points: points.to_vec(),
            stepped,
        }
    }

    /// The same points with the first of them at `start`.
    pub(super) fn starting(&self, start: TickSpan) -> Self {
        let first = self.points.first().map_or(0, |point| point.at.as_u64());
        let points = self.points.iter().map(|point| {
            let after = point.at.as_u64().saturating_sub(first);
            Knot {
                at: TickSpan::new(start.as_u64().saturating_add(after)),
                ..*point
            }
        });
        Self {
            points: points.collect(),
            stepped: self.stepped,
        }
    }

    /// The points for a lane that ends at `end`, if it does.
    pub(super) fn fit(&self, stepped: bool, end: Option<TickSpan>) -> Result<&[Knot], Error> {
        if stepped && !self.stepped {
            return Err(SWITCH.into());
        }
        let last = self.points.last().map(|point| point.at);
        if last > end && end.is_some() {
            return Err("The copied points go on after the end of the pattern".into());
        }
        Ok(&self.points)
    }
}

impl Curves {
    pub(super) fn copy(&self, points: &[Knot], stepped: bool) -> Result<(), RuntimeError> {
        self.copied.set(Some(Copied::new(points, stepped)))?;
        let text = format!("Copied {}", count(points));
        self.message.set(Message::info(text))
    }
}

/// How many points, for a message.
pub(super) fn count(points: &[Knot]) -> String {
    match points.len() {
        1 => "1 point".to_owned(),
        many => format!("{many} points"),
    }
}

#[cfg(test)]
mod tests;
