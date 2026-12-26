//! The parameters of a module that something else in the project can point at.
use super::{field, spec};
use crate::document::Error;
use perty_project::{
    authoring::parameter_domains, graph::NodeDefinition, parameter_reference::ParameterSelector,
    values::ParameterKey,
};

/// One parameter, by the name its card shows.
pub(crate) struct Addressable {
    /// Unique within the module.
    pub key: String,
    pub label: String,
    /// The path of the field in the module's definition.
    pub path: String,
    pub selector: ParameterSelector,
    /// The parameter is a switch and has no values between its two states.
    pub switch: bool,
}

/// Everything in the module that has an address of its own. A field inside an array
/// has none.
pub(crate) fn addressable(definition: &NodeDefinition) -> Result<Vec<Addressable>, Error> {
    if let NodeDefinition::Script(script) = definition {
        return Ok(spec::script_parameters(script)?
            .into_iter()
            .map(|(id, label)| Addressable {
                key: format!("parameter-{}", id.as_u16()),
                label,
                path: format!("/parameters/{}", id.as_u16()),
                selector: ParameterSelector::Script(id),
                switch: false,
            })
            .collect());
    }
    let kind = spec::ModuleType::of(definition)?;
    parameter_domains::fields(kind.variant())
        .map(|domain| (domain, domain.path.trim_start_matches('/')))
        .filter(|(_, key)| !key.contains('/'))
        .map(|(domain, key)| {
            let label = (kind.info.and_then(|info| info.field(domain.path)))
                .map_or_else(|| field::caption(key), |text| text.text.label.to_owned());
            Ok(Addressable {
                key: key.to_owned(),
                label,
                path: domain.path.to_owned(),
                selector: ParameterKey::try_from(key.to_owned())?.into(),
                switch: matches!(field::kind(domain)?, field::Kind::Switch),
            })
        })
        .collect()
}
