//! Values that a control can edit.
use super::*;

/// How a control's value family appears in the document.
pub(in crate::views::module) trait Scalar:
    ParameterValue + PartialEq
{
    fn token(&self) -> Result<String, Error>;
    fn decode(value: &Value) -> Result<Self, Error>;
    /// The specification extended to hold a value beyond its present ends.
    fn widen(spec: &ParameterSpec<Self>, value: &Self)
    -> Result<ParameterSpec<Self>, RuntimeError>;
}

impl Scalar for f32 {
    fn token(&self) -> Result<String, Error> {
        Ok(serde_json::to_string(self)?)
    }
    fn decode(value: &Value) -> Result<Self, Error> {
        Ok(serde_json::from_value(value.clone())?)
    }
    fn widen(spec: &ParameterSpec<f32>, value: &f32) -> Result<ParameterSpec<f32>, RuntimeError> {
        let low = spec.minimum().min(*value);
        let mapping = if low <= 0. && spec.mapping() == ParameterMapping::Logarithmic {
            ParameterMapping::Linear
        } else {
            spec.mapping()
        };
        Ok(ParameterSpec::new(
            spec.name(),
            low,
            spec.maximum().max(*value),
            spec.default_value(),
        )?
        .with_mapping(mapping)?)
    }
}

impl Scalar for i64 {
    fn token(&self) -> Result<String, Error> {
        Ok(self.to_string())
    }
    fn decode(value: &Value) -> Result<Self, Error> {
        value.as_i64().ok_or_else(|| "Expected an integer".into())
    }
    fn widen(spec: &ParameterSpec<i64>, value: &i64) -> Result<ParameterSpec<i64>, RuntimeError> {
        Ok(ParameterSpec::stepped(
            spec.name(),
            spec.minimum().min(*value),
            spec.maximum().max(*value),
            spec.default_value(),
        )?)
    }
}

impl Scalar for bool {
    fn token(&self) -> Result<String, Error> {
        Ok(self.to_string())
    }
    fn decode(value: &Value) -> Result<Self, Error> {
        value.as_bool().ok_or_else(|| "Expected a switch".into())
    }
    fn widen(spec: &ParameterSpec<bool>, _: &bool) -> Result<ParameterSpec<bool>, RuntimeError> {
        Ok(spec.clone())
    }
}

/// A choice is identified by its native JSON token.
impl Scalar for ChoiceId {
    fn token(&self) -> Result<String, Error> {
        Ok(self.as_str().to_owned())
    }
    fn decode(value: &Value) -> Result<Self, Error> {
        Ok(Self::new(value.to_string())?)
    }
    fn widen(
        spec: &ParameterSpec<ChoiceId>,
        value: &ChoiceId,
    ) -> Result<ParameterSpec<ChoiceId>, RuntimeError> {
        let mut options = spec.options().to_vec();
        options.push(ChoiceOption::new(value.clone(), value.as_str()));
        Ok(ParameterSpec::choices(
            spec.name(),
            options,
            spec.default_value(),
        )?)
    }
}
