//! Reads the fields of native modules and scripts.
use super::*;

/// The configuration's keys as its type declares them.
struct Keys(Vec<String>);

impl<'de> serde::Deserialize<'de> for Keys {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Reader;
        impl<'de> Visitor<'de> for Reader {
            type Value = Keys;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("a node configuration")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Keys, A::Error> {
                let mut keys = Vec::new();
                while let Some((key, IgnoredAny)) = map.next_entry()? {
                    keys.push(key);
                }
                Ok(Keys(keys))
            }
        }
        deserializer.deserialize_map(Reader)
    }
}

/// Reads every field of a node, in authored or declared order.
pub(in crate::views::module) fn read(owner: ParameterOwner<'_>) -> Result<Vec<Field>, Error> {
    match owner {
        ParameterOwner::Native(_) => native(owner),
        ParameterOwner::Script { .. } => script(owner),
    }
}

pub(super) fn native(owner: ParameterOwner<'_>) -> Result<Vec<Field>, Error> {
    let ParameterOwner::Native(definition) = owner else {
        return Ok(Vec::new());
    };
    let encoded = serde_json::to_string(definition)?;
    let outer: BTreeMap<String, Keys> = serde_json::from_str(&encoded)?;
    let (variant, Keys(declared)) = outer.into_iter().next().ok_or("Missing native variant")?;
    let authored = presentation::module(&variant);
    let mut fields = Vec::new();
    for descriptor in owner.descriptors()? {
        let path = descriptor["path"].as_str().ok_or("Missing field path")?;
        let domain = parameter_domains::field(&variant, path).ok_or("Unregistered field")?;
        let mut parts = path.trim_start_matches('/').split('/');
        let root = parts.next().unwrap_or_default();
        let row = parts.next().and_then(|row| row.parse::<usize>().ok());
        let position = declared.iter().position(|key| key == root);
        let (place, order, mut label, short, about) = match authored.and_then(|m| m.field(path)) {
            Some(placed) => {
                let group = authored.and_then(|m| m.groups.get(placed.group));
                (
                    Place {
                        group: placed.group,
                        title: group.map_or("", |group| group.title),
                        advanced: group.is_some_and(|group| group.tier == Tier::Advanced),
                    },
                    placed.order,
                    placed.text.label.to_owned(),
                    placed.text.caption.to_owned(),
                    Some(placed.text.description),
                )
            }
            // A field newer than its module's text still gets a control.
            None => (
                Place::OPENING,
                position.unwrap_or(usize::MAX),
                caption(root),
                caption(root),
                None,
            ),
        };
        if let Some(row) = row {
            label = format!("{label} {}", row + first_row(root));
        }
        let kind = kind(domain)?;
        let named = match about {
            Some(about) => format!("{label} — {about}"),
            None => label.clone(),
        };
        let help = format!("{named}\n{}", help(domain));
        let hint = match travel_note(domain) {
            Some(travel) => format!("{named}\n{travel}"),
            None => named,
        };
        let value = descriptor["native_value"].clone();
        let reset = match &descriptor["default_value"] {
            Value::Null if domain.default_value.is_none() => value.clone(),
            default => default.clone(),
        };
        fields.push((
            (place.group, row.unwrap_or(0), order),
            Field {
                place,
                path: path.to_owned(),
                label,
                caption: short,
                help,
                hint,
                readout: Readout::of(domain),
                kind,
                value,
                reset,
                indexed: true,
            },
        ));
    }
    fields.sort_by_key(|(order, _)| *order);
    Ok(fields.into_iter().map(|(_, field)| field).collect())
}

fn script(owner: ParameterOwner<'_>) -> Result<Vec<Field>, Error> {
    owner
        .descriptors()?
        .into_iter()
        .map(|d| {
            let text = |key: &str| d[key].as_str();
            let number =
                |key: &str| -> Result<f32, Error> { Ok(serde_json::from_value(d[key].clone())?) };
            let name = text("name").ok_or("Missing Script parameter name")?;
            let label = text("label")
                .filter(|label| !label.trim().is_empty())
                .map_or_else(|| caption(name), str::to_owned);
            let unit = text("display_unit").unwrap_or_default();
            let (minimum, maximum) = (number("native_minimum")?, number("native_maximum")?);
            let readout = Readout {
                scale: if unit == "%" {
                    Scale::Percent
                } else {
                    Scale::Native
                },
                unit: unit.into(),
            };
            let named = text("description").map_or_else(
                || label.clone(),
                |description| format!("{label} — {description}"),
            );
            // The program declares its range; that is where the dial travels.
            let help = if minimum < maximum {
                format!(
                    "{named}\nTravel: {}–{} {unit}",
                    readout.exact(minimum),
                    readout.exact(maximum)
                )
                .trim_end()
                .to_owned()
            } else {
                named
            };
            Ok(Field {
                place: Place::OPENING,
                path: text("path").ok_or("Missing Script address")?.to_owned(),
                help: help.clone(),
                hint: help,
                caption: label.clone(),
                label,
                readout,
                // A declaration may fix its value with an empty range, which
                // no dial can travel.
                kind: if minimum < maximum {
                    Kind::Dial(Travel {
                        scale: None,
                        minimum,
                        maximum,
                        curve: DialCurve::Linear,
                    })
                } else {
                    Kind::Reference(parameter_domains::grid::Exact::Reference)
                },
                value: d["native_value"].clone(),
                reset: d["default_value"].clone(),
                indexed: false,
            })
        })
        .collect()
}
