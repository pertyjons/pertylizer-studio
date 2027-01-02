//! The parameters of a module that something else in the project can point at.
use super::{field, spec};
use crate::document::Error;
use perty_project::{
    authoring::{
        parameter_domains,
        parameter_fields::{self, ParameterOwner},
        presentation,
    },
    graph::NodeDefinition,
    parameter_reference::ParameterSelector,
    values::ParameterKey,
};

/// One parameter, by the name its card shows.
pub(crate) struct Addressable {
    /// Unique within the module.
    pub key: String,
    /// The entry of a list that it belongs to, such as a segment.
    pub group: Option<String>,
    /// Its name in the group.
    pub label: String,
    pub help: Option<&'static str>,
    /// The path of the field in the module's definition.
    pub path: String,
    pub selector: ParameterSelector,
    pub shape: Shape,
    pub script_range: Option<(f64, f64, &'static str)>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Shape {
    Dial,
    /// It has no values between its two states.
    Switch,
    Other,
}

impl Addressable {
    /// The name that tells it from all others in the module.
    pub fn name(&self) -> String {
        in_group(self.group.as_deref(), &self.label)
    }

    /// What a menu lists it under.
    pub fn heading(&self, module: &str) -> String {
        match &self.group {
            Some(group) => format!("{module} › {group}"),
            None => module.to_owned(),
        }
    }
}

pub(crate) fn in_group(group: Option<&str>, label: &str) -> String {
    group.map_or_else(|| label.to_owned(), |group| format!("{group} → {label}"))
}

/// Everything in the module that has an address of its own. Those of one entry of a list
/// follow each other.
pub(crate) fn addressable(definition: &NodeDefinition) -> Result<Vec<Addressable>, Error> {
    if let NodeDefinition::Script(script) = definition {
        return Ok(spec::script_fields(script)
            .map(|(id, label, param)| Addressable {
                script_range: (param.min < param.max).then(|| {
                    let factor = if param.unit == perty_script::ParameterUnit::Percent {
                        100.
                    } else {
                        1.
                    };
                    (
                        f64::from(param.min) * factor,
                        f64::from(param.max) * factor,
                        param.unit.suffix().trim(),
                    )
                }),
                key: format!("parameter-{}", id.as_u16()),
                group: None,
                label,
                help: None,
                path: format!("/parameters/{}", id.as_u16()),
                selector: ParameterSelector::Script(id),
                shape: Shape::Dial,
            })
            .collect());
    }
    let info = presentation::module(&ParameterOwner::Native(definition).variant()?);
    let mut settings = parameter_fields::settings(definition)?;
    settings.sort_by_key(|(domain, position)| (domain.in_list(), *position));
    (settings.into_iter())
        .map(|(domain, position)| {
            let key = domain.key_at(position);
            let text = info.and_then(|info| info.field(domain.path));
            let (group, label) = match domain.key.split_once('*') {
                // A list with one setting in each entry needs no name for the setting.
                Some((list, "")) => (None, numbered(list, position)),
                Some((list, role)) => (
                    Some(numbered(list, position)),
                    text.as_ref().map_or_else(
                        || field::caption(role.trim_start_matches('_')),
                        |placed| placed.text.caption.to_owned(),
                    ),
                ),
                None => (
                    None,
                    text.as_ref().map_or_else(
                        || field::caption(&key),
                        |placed| placed.text.label.to_owned(),
                    ),
                ),
            };
            Ok(Addressable {
                script_range: None,
                group,
                label,
                help: text.map(|placed| placed.text.description),
                path: domain.path_at(position),
                selector: ParameterKey::try_from(key.clone())?.into(),
                shape: match field::kind(domain)? {
                    field::Kind::Switch => Shape::Switch,
                    field::Kind::Dial(_) => Shape::Dial,
                    _ => Shape::Other,
                },
                key,
            })
        })
        .collect()
}

/// How a card keys the setting with this key: `segments-0-level` for `segment_1_level`.
pub(crate) fn part_key(variant: &str, key: String) -> String {
    match parameter_domains::named(variant, &key) {
        Some((domain, entry)) => (domain.path_at(entry).trim_start_matches('/')).replace('/', "-"),
        None => key,
    }
}

/// An entry by the name of its list in the keys, `segment_`, and its number.
fn numbered(list: &str, position: usize) -> String {
    format!(
        "{} {}",
        field::caption(list.trim_end_matches('_')),
        position + 1
    )
}
