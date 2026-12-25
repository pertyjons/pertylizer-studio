//! Exact decimal-bound comparison before binary32 narrowing.
use crate::values::ValueError;
use std::cmp::Ordering;

/// Input is a RawValue's JSON token; malformed/non-numeric tokens refuse too.
/// Exponent saturation dominates every possible in-memory mantissa length.
pub(crate) fn compare_integer(text: &str, bound: &[u8]) -> Result<Ordering, ValueError> {
    let bound = std::str::from_utf8(bound).map_err(|_| ValueError::Scalar)?;
    let negative_bound = bound.starts_with('-');
    let magnitude_bound = bound.trim_start_matches('-');
    let bound_is_zero = magnitude_bound.bytes().all(|b| b == b'0' || b == b'.');
    let unsigned = text.strip_prefix('-').unwrap_or(text);
    if !unsigned.as_bytes().first().is_some_and(u8::is_ascii_digit) || bound.is_empty() {
        return Err(ValueError::Scalar);
    }
    let (mantissa, exponent) = unsigned
        .split_once('e')
        .or_else(|| unsigned.split_once('E'))
        .unwrap_or((unsigned, "0"));
    let integer_digits = i128::try_from(mantissa.find('.').unwrap_or(mantissa.len()))
        .map_err(|_| ValueError::Scalar)?;
    let mut leading_zeroes = 0_i128;
    let mut nonzero = false;
    for byte in mantissa.bytes() {
        if byte == b'.' {
            continue;
        }
        if !byte.is_ascii_digit() {
            return Err(ValueError::Scalar);
        }
        if !nonzero {
            if byte == b'0' {
                leading_zeroes += 1;
            } else {
                nonzero = true;
            }
        }
    }
    if !nonzero {
        return Ok(if bound_is_zero {
            Ordering::Equal
        } else if negative_bound {
            Ordering::Greater
        } else {
            Ordering::Less
        });
    }
    let negative = text.starts_with('-');
    if bound_is_zero || negative != negative_bound {
        return Ok(if negative {
            Ordering::Less
        } else {
            Ordering::Greater
        });
    }
    let signed = |order: Ordering| if negative { order.reverse() } else { order };
    let (negative, digits) = if let Some(rest) = exponent.strip_prefix('-') {
        (true, rest)
    } else {
        (false, exponent.strip_prefix('+').unwrap_or(exponent))
    };
    let mut power = 0_i128;
    for byte in digits.bytes() {
        if !byte.is_ascii_digit() {
            return Err(ValueError::Scalar);
        }
        power = power
            .saturating_mul(10)
            .saturating_add(i128::from(byte - b'0'));
    }
    if negative {
        power = -power;
    }
    let leading_power = power
        .saturating_add(integer_digits)
        .saturating_sub(leading_zeroes)
        .saturating_sub(1);
    let bound_integer = magnitude_bound.find('.').unwrap_or(magnitude_bound.len());
    let digits = || magnitude_bound.bytes().filter(|b| *b != b'.');
    let leading = digits().take_while(|b| *b == b'0').count();
    let bound_power = i128::try_from(bound_integer).map_err(|_| ValueError::Scalar)?
        - i128::try_from(leading).map_err(|_| ValueError::Scalar)?
        - 1;
    match leading_power.cmp(&bound_power) {
        Ordering::Equal => {}
        other => return Ok(signed(other)),
    }
    let mut actual = mantissa
        .bytes()
        .filter(|b| *b != b'.')
        .skip_while(|b| *b == b'0');
    let mut expected = digits().skip(leading);
    loop {
        let a = actual.next();
        let b = expected.next();
        if a.is_none() && b.is_none() {
            return Ok(Ordering::Equal);
        }
        match a.unwrap_or(b'0').cmp(&b.unwrap_or(b'0')) {
            Ordering::Equal => {}
            other => return Ok(signed(other)),
        }
    }
}
