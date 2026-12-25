//! A node's fields as an editor sees them: the register's limits, units and
//! choices, with the authored presentation where one exists.
mod help;
mod read;
mod readout;
use help::travel_note;
pub(super) use help::{caption, help};
pub(super) use read::read;
pub(super) use readout::Readout;
use readout::Scale;
pub(super) mod grid;
use crate::components::LogScale;
use crate::document::Error;
use perty_project::authoring::{
    parameter_domains::{self, ChoiceOption, ParameterDomain},
    parameter_fields::ParameterOwner,
    presentation::{self, Tier},
};
use serde::de::{Deserializer, IgnoredAny, MapAccess, Visitor};
use serde_json::Value;
use std::{collections::BTreeMap, rc::Rc};

/// Where a control's preferred travel lies, in native units.
#[derive(Clone, Debug)]
pub(super) struct Travel {
    pub minimum: f32,
    pub maximum: f32,
    pub curve: Curve,
    /// A progressive dial's fixed logarithmic scale, which a typed value
    /// never widens. See `LogScale`.
    pub scale: Option<LogScale>,
}

/// Fields with a progressive dial: the lowest and highest value of its scale,
/// and the value from which it is drawn warm, in native units. The native
/// range must hold the whole scale. LFO Rate turns warm at 20 Hz, where its
/// modulation stops being heard as movement and is heard as sidebands.
const PROGRESSIVE: &[(&str, &str, f32, f32, f32)] = &[("lfo", "/rate", 0.01, 1000.0, 20.0)];
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Curve {
    Linear,
    Logarithmic,
    Quadratic,
}

#[derive(Clone, Debug)]
pub(super) enum Kind {
    Dial(Travel),
    Step {
        minimum: i64,
        maximum: i64,
    },
    Switch,
    /// A fixed set of values. `exact` adds typed entry where the authored type
    /// also admits values between the renderer's settings. `groups` names the
    /// heading an option is listed under, by its value's JSON token; a grouped
    /// option's label is its name within the group.
    Choice {
        options: Vec<ChoiceOption>,
        exact: Option<Travel>,
        groups: BTreeMap<String, String>,
    },
    /// An identity shown and typed as its native JSON token.
    Reference(parameter_domains::grid::Exact),
}

/// The part of a card a field belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Place {
    pub group: usize,
    pub title: &'static str,
    pub advanced: bool,
}

impl Place {
    const OPENING: Self = Self {
        group: 0,
        title: "",
        advanced: false,
    };
}

pub(super) struct Field {
    pub place: Place,
    /// The address relative to the node, `/attack` or `/segments/2/level`.
    pub path: String,
    pub label: String,
    /// The caption on a card, where the column or row supplies the context.
    pub caption: String,
    /// Everything known about the field: shown in the tree.
    pub help: String,
    /// What the field is and where its dial travels: a card's small tooltip.
    pub hint: String,
    pub readout: Readout,
    pub kind: Kind,
    pub value: Value,
    /// What Reset restores. A required reference keeps its current value.
    pub reset: Value,
    /// Whether a number in the address is an array position. A Script
    /// parameter's number is its stable identity instead.
    pub indexed: bool,
}

impl Field {
    /// The address as an element key and tree key suffix.
    pub fn key(&self) -> &str {
        self.path.trim_start_matches('/')
    }
    /// A value of this field as a reader sees it.
    pub fn shown(&self, value: &Value) -> String {
        match &self.kind {
            Kind::Choice {
                options, groups, ..
            } => options
                .iter()
                .find(|option| option.value == *value)
                .map_or_else(
                    || value.to_string(),
                    |option| match groups.get(&option.value.to_string()) {
                        Some(group) => format!("{group} › {}", option.label),
                        None => option.label.clone(),
                    },
                ),
            Kind::Switch => if value == &Value::Bool(true) {
                "On"
            } else {
                "Off"
            }
            .into(),
            Kind::Dial(_) => serde_json::from_value(value.clone()).map_or_else(
                |_| value.to_string(),
                |native| self.readout.with_unit(&self.readout.compact(native)),
            ),
            Kind::Step { .. } | Kind::Reference(_) => self.readout.with_unit(&value.to_string()),
        }
    }
    /// The array, row and column of an indexed field.
    pub fn cell(&self) -> Option<(&str, usize, &str)> {
        if !self.indexed {
            return None;
        }
        let mut parts = self.key().splitn(3, '/');
        let array = parts.next()?;
        let row = parts.next()?.parse().ok()?;
        Some((array, row, parts.next().unwrap_or(array)))
    }
}

fn travel(domain: &ParameterDomain) -> Option<Travel> {
    let minimum = domain.to_native(domain.minimum? as f64) as f32;
    let maximum = domain.to_native(domain.maximum? as f64) as f32;
    let scale = PROGRESSIVE
        .iter()
        .find(|(variant, path, ..)| (*variant, *path) == (domain.variant, domain.path))
        .filter(|(.., low, high, _)| {
            domain.native_bounds.is_some_and(|bounds| {
                bounds.minimum <= f64::from(*low) && bounds.maximum >= f64::from(*high)
            })
        })
        .and_then(|(.., low, high, warm)| LogScale::new(*low, *high, *warm));
    Some(Travel {
        minimum,
        scale,
        maximum: if domain.upper_exclusive {
            maximum.next_down()
        } else {
            maximum
        },
        curve: match domain.scale {
            s if s.starts_with("logarithmic") => Curve::Logarithmic,
            "exponential" | "squared" | "quadratic (Studio)" => Curve::Quadratic,
            _ => Curve::Linear,
        },
    })
}

pub(super) fn kind(domain: &ParameterDomain) -> Result<Kind, Error> {
    if domain.authored_type == "bool" {
        return Ok(Kind::Switch);
    }
    let options = domain.choice_options()?;
    if !options.is_empty() {
        let exact = travel(domain).filter(|_| !domain.is_integer());
        return Ok(Kind::Choice {
            options,
            exact,
            groups: BTreeMap::new(),
        });
    }
    Ok(match (domain.minimum, domain.maximum) {
        (Some(minimum), Some(maximum)) if domain.is_integer() => Kind::Step { minimum, maximum },
        _ => travel(domain).map_or(
            Kind::Reference(parameter_domains::grid::Exact::Reference),
            Kind::Dial,
        ),
    })
}

/// The number of an array's first row. Segments are numbered as the loop and
/// sustain fields refer to them.
pub(super) fn first_row(array: &str) -> usize {
    usize::from(array != "segments")
}
