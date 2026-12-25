//! Values that editors drawn as one control report about their content.
use pert_ui::InspectValue as Value;

pub(crate) fn number(value: impl TryInto<u32>) -> Value {
    // Rows, voices and ticks fit. A larger value is shown as unknown.
    value.try_into().map_or_else(
        |_| Value::Text("out of range".into()),
        |value| Value::Number(f64::from(value)),
    )
}

/// A project identity in full, which can be larger than a number holds exactly.
pub(crate) fn identity(value: u64) -> Value {
    Value::Text(value.to_string())
}

pub(crate) fn object<const N: usize>(fields: [(&str, Value); N]) -> Value {
    Value::Object(fields.map(|(name, value)| (name.to_owned(), value)).into())
}
