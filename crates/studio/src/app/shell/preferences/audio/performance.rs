//! Measurements belong to this dialog. They can only populate the draft.
use super::*;

impl Page {
    pub(super) fn performance(
        &self,
        prefs: &Preferences,
        run: impl Fn(&mut EventContext) -> Result<(), RuntimeError> + 'static,
        select: impl Fn(&mut EventContext) -> Result<(), RuntimeError> + 'static,
    ) -> Result<Element, RuntimeError> {
        let owner = &prefs.audio;
        let ready = ReadSignal::combine((&owner.enabled, &owner.working), |(enabled, busy)| {
            *enabled && !*busy
        })?;
        let can_select = ReadSignal::combine(
            (&ready, &self.report, &self.request),
            |(ready, report, draft)| {
                *ready
                    && report
                        .as_ref()
                        .and_then(|r| r.recommendation)
                        .is_some_and(|o| o.endpoint == draft.endpoint)
            },
        )?;
        let results = self.report.map(|report| {
            report.as_ref().map_or_else(String::new, |report| {
                format!("{}\n{}", report.summary(), report.details)
            })
        })?;
        let help = concat!(
            "Silent synth test on the selected output. Percentages show DSP time ",
            "as a share of each block. Use recommendation edits the draft only."
        );
        Ok(Column::new([
            Row::new([
                Button::new("Run performance test", run)
                    .enabled(ready)
                    .key("calibrate"),
                Button::new("Use recommendation", select)
                    .enabled(can_select)
                    .key("recommend"),
            ])
            .gap(6)
            .key("actions"),
            SelectableText::new(help).wrap(true).key("performance-help"),
            SelectableText::new(results).wrap(true).key("measurements"),
        ])
        .gap(6)
        .key("performance"))
    }
}

#[cfg(test)]
mod tests;
