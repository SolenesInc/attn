pub fn parse_number(raw: &str) -> Option<f64> {
    let trimmed = raw.trim();
    if !is_number(trimmed) {
        return None;
    }
    let value: f64 = trimmed.parse().ok()?;
    value.is_finite().then_some(value + 0.0)
}

fn is_number(text: &str) -> bool {
    let unsigned = |text: &str| text.strip_prefix(['+', '-']).unwrap_or(text).to_owned();
    let digits = |text: &str| !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
    let text = unsigned(text);
    let (mantissa, exponent) = match text.split_once(['e', 'E']) {
        Some((mantissa, exponent)) => (mantissa, Some(unsigned(exponent))),
        None => (text.as_str(), None),
    };
    let mantissa = match mantissa.split_once('.') {
        Some((whole, part)) => (whole.is_empty() || digits(whole)) && digits(part),
        None => digits(mantissa),
    };
    mantissa && exponent.is_none_or(|exponent| digits(&exponent))
}

pub fn is_whole(value: f64) -> bool {
    value.trunc() == value
}

pub fn format_number(value: f64) -> String {
    let value = value + 0.0;
    if value.abs() < 1e15 && (value == 0.0 || value.abs() >= 1e-6) {
        return positional(value);
    }
    let text = scientific(value);
    let Some((digits, exponent)) = text.split_once('e') else {
        return text;
    };
    match exponent.strip_prefix('-') {
        Some(exponent) => format!("{digits}e-{exponent:0>2}"),
        None => format!("{digits}e+{exponent:0>2}"),
    }
}

/// `{value:e}` with Go's last digit: of two shortest spellings that are equally near, the even one.
pub fn scientific(value: f64) -> String {
    let shortest = format!("{value:e}");
    let Some((mantissa, _)) = shortest.split_once('e') else {
        return shortest;
    };
    let digits = mantissa.bytes().filter(u8::is_ascii_digit).count();
    let even = format!("{value:.*e}", digits - 1);
    match even.parse() == Ok(value) {
        true => even,
        false => shortest,
    }
}

/// `{value}` with the digits of `scientific`.
pub fn positional(value: f64) -> String {
    let text = scientific(value);
    let Some((mantissa, exponent)) = text.split_once('e') else {
        return text;
    };
    let exponent: i32 = exponent.parse().unwrap_or_default();
    let (sign, mantissa) = match mantissa.strip_prefix('-') {
        Some(mantissa) => ("-", mantissa),
        None => ("", mantissa),
    };
    let digits = mantissa.replace('.', "");
    let zeros = |count: usize| "0".repeat(count);
    let after_first = exponent.unsigned_abs() as usize;
    if exponent < 0 {
        return format!("{sign}0.{}{digits}", zeros(after_first - 1));
    }
    match digits.split_at_checked(after_first + 1) {
        Some((whole, "")) => format!("{sign}{whole}"),
        Some((whole, part)) => format!("{sign}{whole}.{part}"),
        None => format!("{sign}{digits}{}", zeros(after_first + 1 - digits.len())),
    }
}
