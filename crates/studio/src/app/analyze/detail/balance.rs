//! How the level moves between left and right during the interval.
use super::*;
use pert_ui::{Align, ColorRole, Element, TextStyle};
use pert_ui_extras::plot::*;

/// The largest difference that is shown, in dB. One silent side is drawn there.
const WIDEST: f64 = 24.;
/// Where neither side is louder than this, in dBFS, there is no balance to show.
const QUIET: f64 = -80.;

/// Unbroken curves of left over right in dB, with gaps where it is quiet.
type Runs = Vec<Vec<(f64, f64)>>;

/// Empty for a mono source, a control signal and silence.
#[derive(Default)]
pub(super) struct Balance {
    pub(super) shown: Runs,
    /// The balance of A, where it can be compared.
    pub(super) reference: Runs,
}

impl Balance {
    pub(super) fn new(selection: &Selection, block: usize) -> Result<Self, Error> {
        let samples = selection.samples()?;
        let aligned = (selection.against.as_deref()).filter(|a| selection.aligned(a));
        Ok(Self {
            shown: selection.balance(samples, block),
            reference: match aligned {
                Some(a) => {
                    let old = a.samples()?;
                    a.balance(&old[..old.len().min(samples.len())], block)
                }
                None => Runs::new(),
            },
        })
    }

    /// None when there is no balance to draw.
    pub(super) fn plot(&self, link: &PlotLink) -> Result<Option<Element>, Error> {
        if self.shown.is_empty() && self.reference.is_empty() {
            return Ok(None);
        }
        let edge = self.edge();
        let mut series = Vec::new();
        for (runs, role, name) in [
            (&self.shown, ColorRole::Primary, "B"),
            (&self.reference, ColorRole::Secondary, "A"),
        ] {
            if !runs.is_empty() {
                series.push(
                    PlotSeries::line_runs(PlotSeriesId::new(), runs.iter().cloned())?
                        .style(PlotStyle::default().role(role))
                        .label(name),
                );
            }
        }
        let plot = Plot::new(link, PlotAxis::linear(-edge, edge)?, series)?
            .y_style(PlotAxisStyle::default().format(side))
            .legend(!self.reference.is_empty())
            .key("balance")
            .with_label("Balance over time")
            .with_grow(1);
        // A low plot has room for the 0 only, so the title tells the direction.
        let title = Label::new("Balance · dB · left above 0, right below")
            .style(TextStyle::Caption)
            .key("balance-title");
        Ok(Some(
            Column::new([title, plot])
                .align(Align::Stretch)
                .key("balance-over-time")
                .with_grow(2),
        ))
    }

    /// Where the plot ends on each side, so that small movements can be seen.
    fn edge(&self) -> f64 {
        let most = (self.shown.iter().chain(&self.reference).flatten())
            .fold(0., |most: f64, (_, value)| most.max(value.abs()));
        [6., 12.]
            .into_iter()
            .find(|&edge| most <= edge)
            .unwrap_or(WIDEST)
    }
}

/// Names the louder side, so that the direction needs no explanation.
fn side(decibels: f64) -> String {
    match decibels.round() {
        0. => "0".into(),
        left if left > 0. => format!("L {left}"),
        right => format!("R {}", -right),
    }
}

impl Selection {
    fn balance(&self, samples: &[[f32; 2]], block: usize) -> Runs {
        if self.clip.mono || self.clip.control() {
            return Runs::new();
        }
        let rate = self.clip.rate.as_f64();
        let points: Vec<_> = readings::curve(samples, block)
            .into_iter()
            .enumerate()
            .map(|(at, [left, right])| {
                let time = (self.bounds.start + at * block) as f64 / rate;
                (left.max(right) > QUIET).then(|| (time, (left - right).clamp(-WIDEST, WIDEST)))
            })
            .collect();
        points
            .split(Option::is_none)
            .filter(|run| !run.is_empty())
            .map(|run| run.iter().copied().flatten().collect())
            .collect()
    }
}

#[cfg(test)]
mod tests;
