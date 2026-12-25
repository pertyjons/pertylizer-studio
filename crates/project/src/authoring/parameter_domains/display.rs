//! Translate textual display units before the native field decoder sees the number.
use super::ParameterDomain;
use serde_json::value::RawValue;
use std::cmp::Ordering;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum DisplayValueError {
    #[error("expected a finite JSON number in the field's display unit")]
    Number,
    #[error("phase is outside its native cycle")]
    Phase,
}

fn number_token(input: &str) -> Result<(&str, f64), DisplayValueError> {
    let text = serde_json::from_str::<&RawValue>(input)
        .map_err(|_| DisplayValueError::Number)?
        .get();
    let number = text.parse::<f64>().map_err(|_| DisplayValueError::Number)?;
    if !number.is_finite() {
        return Err(DisplayValueError::Number);
    }
    Ok((text, number))
}
pub fn parse_percent(input: &str) -> Result<String, DisplayValueError> {
    let (text, _) = number_token(input)?;
    let (mantissa, exponent) = text.split_once(['e', 'E']).unwrap_or((text, "0"));
    let power: i64 = exponent.parse().map_err(|_| DisplayValueError::Number)?;
    let exponent = power.checked_sub(2).ok_or(DisplayValueError::Number)?;
    Ok(format!("{mantissa}e{exponent}"))
}

impl ParameterDomain {
    /// Preserve decimal digits across powers of ten so rounding cannot admit an
    /// out-of-domain input at a strict native boundary.
    pub fn display_token_to_native(&self, input: &str) -> Result<String, DisplayValueError> {
        let (text, number) = number_token(input)?;
        if self.minimum.is_none() {
            return Err(DisplayValueError::Number);
        }
        let factor = self.display_units_per_native_unit;
        if factor == 1.0 {
            return Ok(text.into());
        }
        if factor == 360.0 {
            let compare = |bound| {
                crate::native::decimal::compare_integer(text, bound)
                    .map_err(|_| DisplayValueError::Number)
            };
            let upper = compare(b"360")?;
            if compare(b"0")? == Ordering::Less
                || upper == Ordering::Greater
                || (self.upper_exclusive && upper == Ordering::Equal)
            {
                return Err(DisplayValueError::Phase);
            }
            let turns = number / factor;
            if turns == 0.0 && compare(b"0")? != Ordering::Equal {
                return Err(DisplayValueError::Number);
            }
            return Ok(turns.to_string());
        }
        let (mantissa, exponent) = text.split_once(['e', 'E']).unwrap_or((text, "0"));
        let power: i64 = exponent.parse().map_err(|_| DisplayValueError::Number)?;
        let (mantissa, shift) = if factor == 64.0 {
            // 1/64 = 15625 * 10^-6. Multiplying decimal digits also retains
            // inputs whose original mantissa would not fit a machine integer.
            let unsigned = mantissa.trim_start_matches('-');
            let decimals = unsigned.split_once('.').map_or(0, |(_, tail)| tail.len());
            let mut digits = Vec::with_capacity(unsigned.len());
            let mut carry = 0_u32;
            for digit in unsigned.bytes().rev().filter(|b| *b != b'.') {
                let value = u32::from(digit - b'0') * 15625 + carry;
                digits.push(char::from_digit(value % 10, 10).ok_or(DisplayValueError::Number)?);
                carry = value / 10;
            }
            let product: String = digits.into_iter().rev().collect();
            let decimal = format!("{carry}{product}");
            let significant = decimal.trim_start_matches('0');
            let significant = if significant.is_empty() {
                "0"
            } else {
                significant
            };
            let sign = if mantissa.starts_with('-') { "-" } else { "" };
            (
                format!("{sign}{significant}"),
                i64::try_from(decimals)
                    .ok()
                    .and_then(|n| n.checked_add(6))
                    .ok_or(DisplayValueError::Number)?,
            )
        } else {
            let shift = if factor == 10.0 {
                1
            } else if factor == 100.0 {
                2
            } else if factor == 1000.0 {
                3
            } else {
                return Err(DisplayValueError::Number);
            };
            (mantissa.to_owned(), shift)
        };
        let exponent = power.checked_sub(shift).ok_or(DisplayValueError::Number)?;
        Ok(format!("{mantissa}e{exponent}"))
    }
}
