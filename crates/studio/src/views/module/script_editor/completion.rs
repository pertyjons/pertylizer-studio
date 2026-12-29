//! Bridge between the Script draft, graph binding choices and YAMS suggestions.
use super::{Error, GraphDefinition, Offer, script};
use crate::icons::Icons;
use pert_ui::{DescribeContext, ReadSignal, Signal, TextArea, TextStyle, prelude::*};
use pert_ui_extras::document::{CompletionTrigger, Document, DocumentCompletion, TextDocument};
use perty_project::scripts::{ScriptDefinition, ScriptDomain};
use perty_script::{
    MAX_SOURCE_LEN,
    completion::{Cursor, Dialect, ModuleMember, complete},
};
use std::{
    collections::BTreeMap,
    num::{NonZeroU8, NonZeroU32},
    rc::Rc,
};

/// Count *all* nodes with a given script prefix in graph order, including
/// nodes without offers, just as offered does. Only menu entries
/// that can be spelled in a src binding are completion candidates.
pub(super) fn addresses(
    graph: &GraphDefinition,
    offers: &[Offer],
) -> Result<Vec<ModuleMember>, Error> {
    let mut counts = BTreeMap::new();
    let mut modules = BTreeMap::new();
    for node in &graph.nodes {
        if let Some(prefix) = script::module_name(&node.definition) {
            let count = counts.entry(prefix).or_insert(0usize);
            *count += 1;
            modules.insert(
                node.id,
                (prefix, NonZeroU32::try_from(u32::try_from(*count)?)?),
            );
        }
    }
    let mut addresses = Vec::new();
    for offer in offers {
        let Some((id, member)) = offer.member() else {
            continue;
        };
        // A menu target may be valid but impossible to spell in YAMS,
        // such as the "out" keyword used as a stereo module prefix.
        if let Some(&(prefix, instance)) = modules.get(&id)
            && let Ok(address) = ModuleMember::new(prefix, instance, member)
        {
            addresses.push(address);
        }
    }
    Ok(addresses)
}

fn suggestions(
    doc: &TextDocument,
    at: usize,
    trigger: CompletionTrigger,
    dialect: Dialect,
    addresses: &[ModuleMember],
    icons: &Icons,
) -> Vec<DocumentCompletion> {
    if doc.len() > MAX_SOURCE_LEN {
        return Vec::new();
    }
    let text = doc.to_string();
    let Ok(cursor) = Cursor::new(&text, at) else {
        return Vec::new();
    };
    let result = complete(cursor, dialect, addresses);
    let range = result.replace.start as usize..result.replace.end as usize;
    // A valid value may also prefix another value, e.g. in and in_l.
    // Keep Enter available for newlines, while Ctrl+Space still lists extensions.
    if trigger == CompletionTrigger::Word
        && at == range.end
        && result
            .items
            .iter()
            .any(|item| item.arguments.is_none() && item.text == text[range.clone()])
    {
        return Vec::new();
    }
    let suffix = text[range.end..].trim_start_matches([' ', '\t']);
    result
        .items
        .into_iter()
        .filter_map(|item| {
            let icon = icons.script.kind(item.kind);
            let mut insert = item.text;
            let label = if let Some(arguments) = item.arguments {
                format!("{insert}({arguments})")
            } else {
                insert.clone()
            };
            let mut caret = insert.len();
            if let Some(arguments) = item.arguments
                && !suffix.starts_with('(')
            {
                insert.push_str("()");
                caret += if arguments.is_empty() { 2 } else { 1 };
            }
            // An identical completion would eat Enter at the end of a statement.
            if (text[range.clone()] == insert && at == range.end)
                || text.len() - range.len() + insert.len() > MAX_SOURCE_LEN
            {
                return None;
            }
            // A YAMS byte boundary can split a grapheme (e.g. a combining
            // mark after an identifier). Omit that edit without touching the draft.
            DocumentCompletion::new(doc, range.clone(), label, &insert, caret)
                .ok()
                .map(|completion| completion.icon(icon))
        })
        .take(usize::from(NonZeroU8::MAX.get()))
        .collect()
}

pub(super) struct Source {
    pub(super) heading: Signal<String>,
    pub(super) field: Element,
    pub(super) draft: ReadSignal<String>,
}

pub(super) fn source(
    cx: &DescribeContext<'_>,
    definition: &ScriptDefinition,
    graph: &GraphDefinition,
    offers: &[Offer],
    name: &str,
    icons: &Rc<Icons>,
) -> Result<Source, Error> {
    let original = definition.source().as_str();
    let Ok(document) = TextDocument::new(original) else {
        // TextDocument rejects CRLF and some control characters. Keep the
        // existing source intact, including when only bindings are applied.
        let heading = cx.signal(format!("Source of {name} · Plain text"));
        let draft = cx.signal(original.to_owned());
        let field = TextArea::new(draft.clone())
            .style(TextStyle::Monospace)
            .key("source");
        return Ok(Source {
            heading,
            field,
            draft: draft.read_only(),
        });
    };
    let dialect = match definition.domain() {
        ScriptDomain::Control => Dialect::Control,
        ScriptDomain::AudioMono => Dialect::AudioMono,
        ScriptDomain::AudioStereo => Dialect::AudioStereo,
    };
    let addresses = addresses(graph, offers)?;
    let document = cx.signal(document);
    let draft = document.map(ToString::to_string)?;
    let title = format!("Source of {name} · Ctrl+Space for suggestions");
    let heading = cx.signal(title.clone());
    let caption = heading.clone();
    let field = document_editor(document, dialect, addresses, icons.clone())
        .on_selection_change(move |selection, doc, _| {
            let hint = if selection.range().is_empty() && doc.len() <= MAX_SOURCE_LEN {
                argument_hint(&doc.to_string(), selection.focus_byte(), dialect)
            } else {
                None
            };
            caption.set(hint.unwrap_or_else(|| title.clone()))
        })
        .key("source");
    Ok(Source {
        heading,
        field,
        draft,
    })
}

fn document_editor(
    document: Signal<TextDocument>,
    dialect: Dialect,
    addresses: Vec<ModuleMember>,
    icons: Rc<Icons>,
) -> Document {
    Document::edit(document)
        .style(TextStyle::Monospace)
        .line_numbers(true)
        .highlight_caret_line(true)
        .completion_provider(".", move |doc, at, trigger| {
            suggestions(doc, at, trigger, dialect, &addresses, &icons)
        })
        .completion_limit(NonZeroU8::MAX)
        .completion_visible_rows(NonZeroU8::new(8).unwrap_or(NonZeroU8::MIN))
}

fn argument_hint(text: &str, at: usize, dialect: Dialect) -> Option<String> {
    // A transient out-of-range caret has no argument hint.
    let cursor = Cursor::new(text, at).ok()?;
    let call = perty_script::completion::signature_at(cursor, dialect)?;
    if call.arguments.is_empty() {
        return Some(format!("{}()", call.name));
    }
    Some(format!(
        "{}({}) · Argument {}",
        call.name,
        call.arguments,
        call.active.as_usize() + 1
    ))
}

#[cfg(test)]
mod tests;
