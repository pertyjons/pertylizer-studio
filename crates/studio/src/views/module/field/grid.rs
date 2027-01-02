//! Map typed grid configurations onto the same controls as the DSP register.
use super::*;
use perty_project::authoring::{
    parameter_domains::grid::{Domain, Exact, domain},
    parameter_fields::grid::GridSource,
};

fn kind(domain: &Domain) -> Result<Kind, Error> {
    Ok(match domain {
        Domain::Step {
            minimum, maximum, ..
        } => Kind::Step {
            minimum: *minimum,
            maximum: *maximum,
        },
        Domain::Switch => Kind::Switch,
        Domain::Options(items) => Kind::Choice {
            options: items
                .iter()
                .map(|value| {
                    Ok(ChoiceOption {
                        label: caption(value.as_str().ok_or("Expected a named option")?),
                        value: value.clone(),
                        help: None,
                    })
                })
                .collect::<Result<_, Error>>()?,
            exact: None,
            groups: BTreeMap::new(),
        },
        Domain::Normalized | Domain::RelativeDepth => Kind::Dial(Travel {
            minimum: if matches!(domain, Domain::Normalized) {
                0.
            } else {
                -1.
            },
            maximum: 1.,
            curve: DialCurve::Linear,
            scale: None,
        }),
        Domain::Float {
            minimum,
            maximum,
            logarithmic,
            ..
        } => Kind::Dial(Travel {
            minimum: *minimum,
            maximum: *maximum,
            curve: if *logarithmic {
                DialCurve::Logarithmic
            } else {
                DialCurve::Linear
            },
            scale: None,
        }),
        Domain::Exact(kind) => Kind::Reference(*kind),
    })
}

pub(in crate::views::module) fn read(source: GridSource<'_>) -> Result<Vec<Field>, Error> {
    let info = source.info()?;
    let values = source.values()?;
    let defaults = source.reset_values()?;
    let mut fields = Vec::new();
    for (group, section) in info.groups.iter().enumerate() {
        for text in section.fields {
            let value = values
                .get(text.key)
                .ok_or("Missing grid parameter")?
                .clone();
            let domain = domain(source, text.key)?;
            let kind = kind(&domain)?;
            let (scale, unit) = match domain {
                Domain::Normalized => (Scale::Percent, "%"),
                Domain::Step { unit, .. } | Domain::Float { unit, .. } => (Scale::Native, unit),
                Domain::Exact(Exact::Ticks) => (Scale::Native, "ticks"),
                _ => (Scale::Native, ""),
            };
            fields.push(Field {
                place: Place {
                    group,
                    title: section.title,
                    advanced: matches!(section.tier, Tier::Advanced),
                },
                path: format!("/{}", text.key),
                label: text.label.into(),
                caption: text.caption.into(),
                help: text.description.into(),
                hint: text.description.into(),
                readout: Readout {
                    scale,
                    unit: unit.into(),
                },
                kind,
                reset: defaults
                    .get(text.key)
                    .ok_or("Missing grid default")?
                    .clone(),
                value,
                indexed: false,
            });
        }
    }
    Ok(fields)
}
