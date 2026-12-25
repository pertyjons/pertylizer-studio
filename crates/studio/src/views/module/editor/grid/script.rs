//! Compile the saved note source with the same portable compiler used for playback.
use super::*;
use crate::components::toolbar;

pub(super) fn editor(
    ui: &impl pert_ui::StateOwner,
    source: &str,
    target: &Target,
) -> Result<Element, Error> {
    let buffer = target
        .owner
        .borrow()
        .note_drafts
        .open(ui, target.node, source)?;
    let changes = ReadSignal::combine(
        (&buffer.text.read_only(), &buffer.saved.read_only()),
        |(text, saved)| text != saved,
    )?;
    let at = target.clone();
    let pending = buffer.clone();
    let apply = toolbar::explained(
        "apply-source",
        Button::new("Apply", move |_| {
            let text = pending.text.get()?;
            let base = Value::String(pending.base.get()?).to_string();
            match Draft::new(&at, &base).publish(Value::String(text.clone()).to_string()) {
                Ok(()) => {
                    pending.saved.set(text.clone())?;
                    pending.base.set(text)?;
                    at.status.set(String::new())
                }
                Err(error) => at.status.set(error.to_string()),
            }
        })
        .enabled(changes.clone()),
        "Save the source to the project",
    );
    let at = target.clone();
    let pending = buffer.clone();
    let revert = toolbar::explained(
        "reload-source",
        Button::new("Reload", move |_| {
            let values = match at.owner.borrow().module_values(at.node) {
                Ok(values) => values,
                Err(error) => return at.status.set(error.to_string()),
            };
            let Some(saved) = values.get(&at.path).and_then(Value::as_str) else {
                return at.status.set("Note Script removed".into());
            };
            pending.saved.set(saved.to_owned())?;
            pending.base.set(saved.to_owned())?;
            pending.text.set(saved.to_owned())?;
            at.status.set(String::new())
        }),
        "Discard the changes and read the project's source again",
    );
    let feedback = buffer.saved.map(|saved| diagnostics(saved))?;
    Ok(Column::new([
        TextArea::new(buffer.text).key("note-source"),
        Row::new([apply, revert]).gap(4).key("source-actions"),
        Label::new(ReadSignal::combine(
            (&changes, &feedback),
            |(dirty, feedback)| {
                if *dirty {
                    "Unapplied changes".to_owned()
                } else {
                    feedback.clone()
                }
            },
        )?)
        .key("note-diagnostics"),
    ])
    .gap(2)
    .key("note-script"))
}

fn diagnostics(source: &str) -> String {
    match perty_script::compile_note_portable(source) {
        Err(error) => error.to_string(),
        Ok((program, messages)) => {
            if let Some(d) = messages
                .iter()
                .find(|d| d.is_error())
                .or_else(|| messages.first())
            {
                let pos = perty_script::span::LineCol::resolve(source, d.span.start);
                format!("{:?} {}:{} · {}", d.severity, pos.line, pos.col, d.message)
            } else if program.is_some() {
                "Saved source compiled".into()
            } else {
                "No note program".into()
            }
        }
    }
}

#[cfg(test)]
mod tests;
