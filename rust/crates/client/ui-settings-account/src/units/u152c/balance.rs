//! Currency presentation without floating-point rounding of fractional values.

use dsh_prelude::anyhow::{Result, anyhow, ensure};

const MAX_OUTPUT_DIGITS: i64 = 1_000_000;

struct Decimal {
    negative: bool,
    digits: Vec<u8>,
    point: i64,
}

impl Decimal {
    fn parse(value: &str) -> Result<Self> {
        let invalid = || anyhow!("invalid Platform balance");
        let (negative, value) = value
            .strip_prefix('-')
            .map_or((false, value), |v| (true, v));
        let (mantissa, exponent) = match value.split_once(['e', 'E']) {
            Some((mantissa, exponent)) => (mantissa, exponent.parse::<i64>()?),
            None => (value, 0),
        };
        let (integer, fraction) = mantissa.split_once('.').unwrap_or((mantissa, ""));
        let mut digits: Vec<_> = integer.bytes().chain(fraction.bytes()).collect();
        ensure!(
            !digits.is_empty() && digits.iter().all(u8::is_ascii_digit),
            "invalid Platform balance"
        );
        let zeros = digits
            .iter()
            .position(|&digit| digit != b'0')
            .unwrap_or(digits.len());
        digits.drain(..zeros);
        let point = (integer.len() as i64 - zeros as i64)
            .checked_add(exponent)
            .ok_or_else(invalid)?;
        Ok(Self {
            negative,
            digits,
            point,
        })
    }

    fn digit(&self, idx: i64) -> u8 {
        usize::try_from(idx)
            .ok()
            .and_then(|idx| self.digits.get(idx))
            .copied()
            .unwrap_or(b'0')
    }
}

/// Format using Platform truncation/rounding; the caller supplies the runtime
/// number locale's integer formatter (the decimal separator is always a dot).
pub fn format_balance_with(
    amount: &str,
    symbol: &str,
    group: impl FnOnce(&str) -> String,
) -> Result<String> {
    let number = Decimal::parse(amount)?;
    if number.digits.is_empty() {
        return Ok(format!("{symbol}0.00"));
    }
    if number.point < -1 {
        let prefix = if number.negative { "-" } else { "<" };
        return Ok(format!("{prefix}{symbol}0.01"));
    }
    ensure!(
        number.point <= MAX_OUTPUT_DIGITS,
        "Platform balance is too large to display"
    );
    let start = (number.point - 1).min(0);
    let mut digits: Vec<_> = (start..number.point + 2)
        .map(|idx| number.digit(idx))
        .collect();
    if number.negative && number.digit(number.point + 2) >= b'5' {
        match digits.iter().rposition(|&digit| digit != b'9') {
            Some(idx) => {
                digits[idx] += 1;
                digits[idx + 1..].fill(b'0');
            }
            None => {
                digits.fill(b'0');
                digits.insert(0, b'1');
            }
        }
    }
    let decimal = String::from_utf8(digits)?;
    let (integer, fraction) = decimal.split_at(decimal.len() - 2);
    Ok(format!(
        "{}{symbol}{}.{fraction}",
        if number.negative { "-" } else { "" },
        group(integer)
    ))
}

/// English/US grouping for the default locale.
pub fn format_balance(amount: &str, symbol: &str) -> Result<String> {
    format_balance_with(amount, symbol, |integer| {
        let mut grouped = String::new();
        for (idx, digit) in integer.chars().enumerate() {
            if idx != 0 && (integer.len() - idx).is_multiple_of(3) {
                grouped.push(',');
            }
            grouped.push(digit);
        }
        grouped
    })
}

pub fn positive(amount: &str) -> bool {
    Decimal::parse(amount).is_ok_and(|value| !value.negative && !value.digits.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_platform_at_sub_cent_and_rounding_boundaries() {
        for (amount, expected) in [
            ("0E-16", "¥0.00"),
            ("5e0", "¥5.00"),
            ("1234.56999", "¥1,234.56"),
            ("1E-8", "<¥0.01"),
            ("0.01", "¥0.01"),
            ("-0.000001", "-¥0.01"),
            ("-12.345", "-¥12.35"),
            ("-0.995", "-¥1.00"),
            ("-99.996", "-¥100.00"),
        ] {
            assert_eq!(format_balance(amount, "¥").unwrap(), expected);
        }
    }
}
