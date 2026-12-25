pub mod filepath;
pub mod html;
pub mod mime;
pub mod pathmatch;
pub mod png;
pub mod regexp;
pub mod text;
pub mod timeparse;
pub mod url;

use std::borrow::Cow;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::engine::{GeneralPurpose, GeneralPurposeConfig};
use base64::{DecodeError, Engine, alphabet};

/// Go's decoder does not mind bits that are left over.
const LENIENT: GeneralPurpose = GeneralPurpose::new(
    &alphabet::STANDARD,
    GeneralPurposeConfig::new().with_decode_allow_trailing_bits(true),
);

/// Go's base64.StdEncoding.DecodeString, which passes over line breaks.
pub fn decode_base64(encoded: &str) -> Result<Vec<u8>, String> {
    let encoded = encoded.replace(['\r', '\n'], "");
    LENIENT.decode(&encoded).map_err(|err| {
        let at = match err {
            DecodeError::InvalidByte(at, _) => at,
            _ => encoded.len() / 4 * 4,
        };
        format!("illegal base64 data at input byte {at}")
    })
}

pub fn duration_string(d: Duration) -> String {
    let nanos = d.as_nanos();
    if nanos == 0 {
        return "0s".to_string();
    }
    if nanos < 1_000 {
        return format!("{nanos}ns");
    }
    if nanos < 1_000_000 {
        return format!("{}µs", trim_fraction(nanos, 1_000));
    }
    if nanos < 1_000_000_000 {
        return format!("{}ms", trim_fraction(nanos, 1_000_000));
    }
    let hours = nanos / 3_600_000_000_000;
    let minutes = (nanos / 60_000_000_000) % 60;
    let seconds = trim_fraction(nanos % 60_000_000_000, 1_000_000_000);
    if hours > 0 {
        format!("{hours}h{minutes}m{seconds}s")
    } else if minutes > 0 {
        format!("{minutes}m{seconds}s")
    } else {
        format!("{seconds}s")
    }
}

fn trim_fraction(value: u128, unit: u128) -> String {
    let whole = value / unit;
    let fraction = value % unit;
    if fraction == 0 {
        return whole.to_string();
    }
    let width = unit.to_string().len() - 1;
    let digits = format!("{fraction:0width$}");
    format!("{whole}.{}", digits.trim_end_matches('0'))
}

pub fn parse_duration(text: &str) -> Option<Duration> {
    let nanos = parse_duration_nanos(text).ok()?;
    Some(Duration::from_nanos(u64::try_from(nanos).ok()?))
}

/// Go's time.ParseDuration with its error texts, in nanoseconds because a Go duration can be negative.
pub fn parse_duration_nanos(text: &str) -> Result<i64, String> {
    let invalid = || format!("time: invalid duration {}", quote(text));
    let (negative, unsigned) = match text.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, text.strip_prefix('+').unwrap_or(text)),
    };
    if unsigned == "0" {
        return Ok(0);
    }
    if unsigned.is_empty() {
        return Err(invalid());
    }
    let mut rest = unsigned;
    let mut total = 0u64;
    while !rest.is_empty() {
        let digits = |text: &str| text.bytes().take_while(u8::is_ascii_digit).count();
        let whole = &rest[..digits(rest)];
        rest = &rest[whole.len()..];
        let fraction = rest.strip_prefix('.').map(|after| &after[..digits(after)]);
        rest = &rest[fraction.map_or(0, |fraction| fraction.len() + 1)..];
        if whole.is_empty() && fraction.unwrap_or_default().is_empty() {
            return Err(invalid());
        }
        let unit = &rest[..rest
            .find(|c: char| c == '.' || c.is_ascii_digit())
            .unwrap_or(rest.len())];
        rest = &rest[unit.len()..];
        let scale: u64 = match unit {
            "" => {
                return Err(format!("time: missing unit in duration {}", quote(text)));
            }
            "ns" => 1,
            "us" | "µs" | "μs" => 1_000,
            "ms" => 1_000_000,
            "s" => 1_000_000_000,
            "m" => 60_000_000_000,
            "h" => 3_600_000_000_000,
            _ => {
                return Err(format!(
                    "time: unknown unit {} in duration {}",
                    quote(unit),
                    quote(text)
                ));
            }
        };
        let whole: u64 = match whole {
            "" => 0,
            digits => digits.parse().map_err(|_| invalid())?,
        };
        let fraction = &fraction.unwrap_or_default();
        let fraction = &fraction[..fraction.len().min(18)];
        let part = fraction.parse::<u64>().unwrap_or(0) as f64;
        let part = part * (scale as f64 / 10f64.powi(fraction.len() as i32));
        total = whole
            .checked_mul(scale)
            .and_then(|nanos| nanos.checked_add(part as u64))
            .and_then(|nanos| nanos.checked_add(total))
            .filter(|nanos| *nanos <= 1 << 63)
            .ok_or_else(invalid)?;
    }
    if negative {
        return Ok((total as i64).wrapping_neg());
    }
    i64::try_from(total).map_err(|_| invalid())
}

pub fn hours(d: Duration) -> f64 {
    let whole = d.as_secs() / 3_600;
    whole as f64 + (d - Duration::from_secs(whole * 3_600)).as_nanos() as f64 / 3.6e12
}

pub fn minutes(d: Duration) -> f64 {
    let whole = d.as_secs() / 60;
    whole as f64 + (d - Duration::from_secs(whole * 60)).as_nanos() as f64 / 6e10
}

/// Go's Duration.Round: to the nearest multiple of the unit, and a half goes up.
pub fn round(d: Duration, unit: Duration) -> Duration {
    let (nanos, unit) = (d.as_nanos(), unit.as_nanos());
    let rounded = (nanos + unit / 2) / unit * unit;
    Duration::from_nanos(u64::try_from(rounded).unwrap_or(u64::MAX))
}

/// A null leaves a field of Go's at its zero value. Go writes one for each list that it never made.
pub fn zero_if_null<'de, D: serde::Deserializer<'de>, T: Default + serde::Deserialize<'de>>(
    from: D,
) -> Result<T, D::Error> {
    use serde::Deserialize;
    Ok(Option::deserialize(from)?.unwrap_or_default())
}

/// A reference that Go holds in a value of its own: an empty text is that value's zero, as a null is.
pub fn none_if_empty<'de, D: serde::Deserializer<'de>, T: serde::Deserialize<'de>>(
    from: D,
) -> Result<Option<T>, D::Error> {
    use serde::Deserialize;
    use serde::de::IntoDeserializer;
    let text: Option<String> = Option::deserialize(from)?;
    let text = text.filter(|text| !text.is_empty());
    text.map(|text| T::deserialize(text.into_deserializer()))
        .transpose()
}

/// Go's json.Marshal, which also escapes what HTML reads as markup. For JSON that is stored.
pub fn json(value: &impl serde::Serialize) -> serde_json::Result<String> {
    let mut written = Vec::new();
    value.serialize(&mut serde_json::Serializer::with_formatter(
        &mut written,
        GoNumbers,
    ))?;
    Ok(escape_html(&tolerant_text(&written)))
}

/// Go's json.Encoder with SetEscapeHTML(false), which still escapes the two line separators.
pub fn json_unescaped(value: &impl serde::Serialize) -> serde_json::Result<String> {
    let mut written = Vec::new();
    value.serialize(&mut serde_json::Serializer::with_formatter(
        &mut written,
        GoNumbers,
    ))?;
    let mut text = tolerant_text(&written).into_owned();
    for separator in ['\u{2028}', '\u{2029}'] {
        if text.contains(separator) {
            text = text.replace(separator, &format!("\\u{:04x}", u32::from(separator)));
        }
    }
    Ok(text)
}

struct GoNumbers;

impl serde_json::ser::Formatter for GoNumbers {
    fn write_f64<W: std::io::Write + ?Sized>(
        &mut self,
        to: &mut W,
        value: f64,
    ) -> std::io::Result<()> {
        to.write_all(crate::gojson::float(value).as_bytes())
    }
}

/// Go's json.MarshalIndent with two spaces.
pub fn json_indent(value: &impl serde::Serialize) -> serde_json::Result<String> {
    Ok(escape_html(&serde_json::to_string_pretty(value)?))
}

fn escape_html(json: &str) -> String {
    let mut escaped = String::with_capacity(json.len());
    for c in json.chars() {
        match c {
            '<' | '>' | '&' | '\u{2028}' | '\u{2029}' => {
                escaped.push_str(&format!("\\u{:04x}", c as u32));
            }
            _ => escaped.push(c),
        }
    }
    escaped
}

pub struct Civil {
    pub year: i64,
    pub month: u32,
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
}

/// Go's zero time, the first of January of the year 1.
pub fn zero_time() -> SystemTime {
    at_unix(-62_135_596_800, 0)
}

/// Whole seconds since 1970, rounded down, and the nanoseconds past them.
fn unix(t: SystemTime) -> (i64, u32) {
    match t.duration_since(UNIX_EPOCH) {
        Ok(after) => (after.as_secs() as i64, after.subsec_nanos()),
        Err(before) => {
            let before = before.duration();
            match before.subsec_nanos() {
                0 => (-(before.as_secs() as i64), 0),
                nanos => (-(before.as_secs() as i64) - 1, 1_000_000_000 - nanos),
            }
        }
    }
}

fn at_unix(secs: i64, nanos: u32) -> SystemTime {
    let whole = Duration::from_secs(secs.unsigned_abs());
    let at = if secs < 0 {
        UNIX_EPOCH - whole
    } else {
        UNIX_EPOCH + whole
    };
    at + Duration::from_nanos(u64::from(nanos))
}

pub fn civil_utc(t: SystemTime) -> Civil {
    let (secs, _) = unix(t);
    let days = secs.div_euclid(86_400);
    let of_day = secs.rem_euclid(86_400);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let year = yoe + era * 400 + i64::from(month <= 2);
    Civil {
        year,
        month,
        day,
        hour: (of_day / 3600) as u32,
        minute: ((of_day / 60) % 60) as u32,
        second: (of_day % 60) as u32,
    }
}

pub fn stamp(t: SystemTime) -> String {
    let c = civil_utc(t);
    format!(
        "{}{:02}{:02}-{:02}{:02}{:02}",
        full_year(c.year),
        c.month,
        c.day,
        c.hour,
        c.minute,
        c.second
    )
}

fn local(seconds: i64) -> libc::tm {
    let seconds = seconds as libc::time_t;
    let mut local: libc::tm = unsafe { std::mem::zeroed() };
    unsafe { libc::localtime_r(&raw const seconds, &raw mut local) };
    local
}

/// Go's time.ParseInLocation of time.DateTime in the machine's time zone.
pub fn parse_local_date_time(text: &str) -> Option<SystemTime> {
    let written = text
        .split_once(' ')
        .map(|(day, time)| format!("{day}T{time}Z"))?;
    let shown = unix(parse_rfc3339(&written)?).0;
    let past_utc = |seconds| local(seconds).tm_gmtoff;
    Some(at_unix(shown - past_utc(shown - past_utc(shown)), 0))
}

/// In the machine's time zone, as Go formats a time.Now().
pub fn log_time(t: SystemTime) -> String {
    let local = local(unix(t).0);
    format!(
        "{}-{:02}-{:02} {:02}:{:02}:{:02}",
        full_year(i64::from(local.tm_year) + 1900),
        local.tm_mon + 1,
        local.tm_mday,
        local.tm_hour,
        local.tm_min,
        local.tm_sec
    )
}

/// The time that Go's log package puts before a line.
pub fn log_stamp(t: SystemTime) -> String {
    log_time(t).replace('-', "/")
}

/// In the machine's time zone, as Go formats a time.Unix() with time.RFC3339.
pub fn rfc3339_local(t: SystemTime) -> String {
    rfc3339_in(t, local(unix(t).0).tm_gmtoff)
}

/// As Go formats a time with time.RFC3339 in a zone that many seconds east of UTC.
pub fn rfc3339_in(t: SystemTime, past_utc: i64) -> String {
    let written = rfc3339(at_unix(unix(t).0 + past_utc, 0));
    if past_utc == 0 {
        return written;
    }
    let minutes = past_utc.abs() / 60;
    format!(
        "{}{}{:02}:{:02}",
        written.trim_end_matches('Z'),
        if past_utc < 0 { '-' } else { '+' },
        minutes / 60,
        minutes % 60
    )
}

pub fn valid_stamp(text: &str) -> bool {
    let bytes = text.as_bytes();
    if bytes.len() != 15
        || bytes[8] != b'-'
        || !bytes
            .iter()
            .enumerate()
            .all(|(i, b)| i == 8 || b.is_ascii_digit())
    {
        return false;
    }
    let field = |from: usize, to: usize| text[from..to].parse::<u32>().unwrap_or(99);
    let (month, day, hour, minute, second) = (
        field(4, 6),
        field(6, 8),
        field(9, 11),
        field(11, 13),
        field(13, 15),
    );
    (1..=12).contains(&month)
        && (1..=days_in_month(field(0, 4), month)).contains(&day)
        && hour < 24
        && minute < 60
        && second < 60
}

fn days_in_month(year: u32, month: u32) -> u32 {
    match month {
        2 if year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400)) => {
            29
        }
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// Go's %q.
pub fn quote(text: &str) -> String {
    let mut quoted = String::from('"');
    for c in text.chars() {
        match c {
            '"' | '\\' => quoted.extend(['\\', c]),
            '\x07' => quoted.push_str("\\a"),
            '\x08' => quoted.push_str("\\b"),
            '\x0c' => quoted.push_str("\\f"),
            '\n' => quoted.push_str("\\n"),
            '\r' => quoted.push_str("\\r"),
            '\t' => quoted.push_str("\\t"),
            '\x0b' => quoted.push_str("\\v"),
            _ if is_printable(c) => quoted.push(c),
            _ => quoted.push_str(&match c as u32 {
                code @ ..=0x7f => format!("\\x{code:02x}"),
                code @ ..=0xffff => format!("\\u{code:04x}"),
                code => format!("\\U{code:08x}"),
            }),
        }
    }
    quoted.push('"');
    quoted
}

fn is_printable(c: char) -> bool {
    let ranges = attn_protocol::go_values::GO_PRINTABLE_RANGES;
    let after = ranges.partition_point(|&(first, _)| first <= c as u32);
    after > 0 && c as u32 <= ranges[after - 1].1
}

/// JSON as Go reads it: bytes that are not UTF-8, and halves of a surrogate pair, become the replacement character.
pub fn tolerant_json(raw: &[u8]) -> Cow<'_, str> {
    let text = tolerant_text(raw);
    let halves = lone_surrogates(text.as_bytes());
    if halves.is_empty() {
        return text;
    }
    let mut mended = text.into_owned();
    for at in halves {
        mended.replace_range(at..at + 6, concat!("\\", "ufffd"));
    }
    Cow::Owned(mended)
}

/// Go reads each byte that is not UTF-8 as one U+FFFD, where from_utf8_lossy joins those of one cut character.
pub fn tolerant_text(raw: &[u8]) -> Cow<'_, str> {
    if let Ok(text) = std::str::from_utf8(raw) {
        return text.into();
    }
    let mut text = String::with_capacity(raw.len());
    for chunk in raw.utf8_chunks() {
        text.push_str(chunk.valid());
        text.extend(chunk.invalid().iter().map(|_| char::REPLACEMENT_CHARACTER));
    }
    text.into()
}

fn lone_surrogates(json: &[u8]) -> Vec<usize> {
    let unit = |at: usize| match json.get(at..at + 6)? {
        [b'\\', b'u', hex @ ..] => u32::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok(),
        _ => None,
    };
    let mut lone = Vec::new();
    let mut at = 0;
    while at < json.len() {
        at += match unit(at) {
            Some(0xd800..=0xdbff) if matches!(unit(at + 6), Some(0xdc00..=0xdfff)) => 12,
            Some(0xd800..=0xdfff) => {
                lone.push(at);
                6
            }
            Some(_) => 6,
            None if json[at] == b'\\' => 2,
            None => 1,
        };
    }
    lone
}

/// Go's "%T (%v)" of a decoded JSON value.
pub fn type_and_value(value: &serde_json::Value) -> String {
    format!("{} ({})", type_name(value), plain(value))
}

pub fn type_name(value: &serde_json::Value) -> &'static str {
    use serde_json::Value::*;
    match value {
        Null => "<nil>",
        Bool(_) => "bool",
        Number(_) => "float64",
        String(_) => "string",
        Array(_) => "[]interface {}",
        Object(_) => "map[string]interface {}",
    }
}

fn plain(value: &serde_json::Value) -> String {
    use serde_json::Value::*;
    match value {
        Null => "<nil>".into(),
        Bool(value) => value.to_string(),
        Number(number) => float(number.as_f64().unwrap_or_default()),
        String(text) => text.clone(),
        Array(items) => {
            let items: Vec<_> = items.iter().map(plain).collect();
            format!("[{}]", items.join(" "))
        }
        Object(fields) => {
            let mut fields: Vec<_> = fields.iter().collect();
            fields.sort_by_key(|(name, _)| *name);
            let fields: Vec<_> = fields
                .into_iter()
                .map(|(name, value)| format!("{name}:{}", plain(value)))
                .collect();
            format!("map[{}]", fields.join(" "))
        }
    }
}

/// Go's "%v" of a float64, which is also how it scans one into a string.
pub fn float(value: f64) -> String {
    if value.is_infinite() {
        return if value < 0.0 { "-Inf" } else { "+Inf" }.to_string();
    }
    let scientific = crate::gojson::scientific(value);
    let (digits, exponent) = scientific.split_once('e').unwrap_or((&scientific, "0"));
    match exponent.parse::<i32>().unwrap_or_default() {
        exponent @ (..=-5 | 6..) => {
            let sign = if exponent < 0 { '-' } else { '+' };
            format!("{digits}e{sign}{:02}", exponent.abs())
        }
        _ => crate::gojson::positional(value),
    }
}

/// Go's json.Compact with HTML escapes, which is how json.Marshal writes a value it was given as JSON.
pub fn compact_json(raw: &str) -> String {
    escape_html(&compact_json_unescaped(raw))
}

/// As `compact_json` with an encoder that leaves HTML as it is.
pub fn compact_json_unescaped(raw: &str) -> String {
    let (mut in_string, mut escaped) = (false, false);
    raw.chars()
        .filter(|c| {
            let keep = in_string || !matches!(c, ' ' | '\t' | '\r' | '\n');
            match c {
                _ if escaped => escaped = false,
                '\\' if in_string => escaped = true,
                '"' => in_string = !in_string,
                _ => {}
            }
            keep
        })
        .collect()
}

pub fn rfc3339_nano(t: SystemTime) -> String {
    let c = civil_utc(t);
    let (_, nanos) = unix(t);
    let base = format!(
        "{}-{:02}-{:02}T{:02}:{:02}:{:02}",
        full_year(c.year),
        c.month,
        c.day,
        c.hour,
        c.minute,
        c.second
    );
    if nanos == 0 {
        return base + "Z";
    }
    format!("{base}.{}Z", format!("{nanos:09}").trim_end_matches('0'))
}

/// Go's time.RFC3339Nano in the machine's zone.
pub fn rfc3339_nano_local(t: SystemTime) -> String {
    let past_second = |time: &str| time.find('T').map_or(time.len(), |t| t + "T15:04:05".len());
    let (whole, exact) = (rfc3339_local(t), rfc3339_nano(t));
    let (second, zone) = whole.split_at(past_second(&whole));
    let fraction = exact[past_second(&exact)..].trim_end_matches('Z');
    format!("{second}{fraction}{zone}")
}

/// Go's 2006-01-02T15:04:05.000000000Z: a fixed width, so the order of the text is the order of the times.
pub fn sortable(t: SystemTime) -> String {
    let (_, nanos) = unix(t);
    format!("{}.{nanos:09}Z", rfc3339(t).trim_end_matches('Z'))
}

/// Go's time.DateTime, in UTC.
pub fn date_time(t: SystemTime) -> String {
    let c = civil_utc(t);
    format!(
        "{}-{:02}-{:02} {:02}:{:02}:{:02}",
        full_year(c.year),
        c.month,
        c.day,
        c.hour,
        c.minute,
        c.second
    )
}

pub fn rfc3339(t: SystemTime) -> String {
    let c = civil_utc(t);
    format!(
        "{}-{:02}-{:02}T{:02}:{:02}:{:02}Z",
        full_year(c.year),
        c.month,
        c.day,
        c.hour,
        c.minute,
        c.second
    )
}

pub fn parse_rfc3339(text: &str) -> Option<SystemTime> {
    timeparse::rfc3339(text.as_bytes()).ok()
}

/// Go writes a year before 1 with four digits behind its sign.
fn full_year(year: i64) -> String {
    let sign = if year < 0 { "-" } else { "" };
    format!("{sign}{:04}", year.unsigned_abs())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations_parse_as_gos_do() {
        for (text, nanos) in [
            ("0", Ok(0)),
            ("+5s", Ok(5_000_000_000)),
            ("-1.5h", Ok(-5_400_000_000_000)),
            (".29s", Ok(290_000_000)),
            ("1h2m3.004s", Ok(3_723_004_000_000)),
            ("1.s", Ok(1_000_000_000)),
            ("9223372036854775807ns", Ok(i64::MAX)),
            ("-9223372036854775808ns", Ok(i64::MIN)),
            (
                "9223372036854775808ns",
                Err("time: invalid duration \"9223372036854775808ns\""),
            ),
            ("", Err("time: invalid duration \"\"")),
            (".s", Err("time: invalid duration \".s\"")),
            ("30", Err("time: missing unit in duration \"30\"")),
            (
                "30days",
                Err("time: unknown unit \"days\" in duration \"30days\""),
            ),
        ] {
            assert_eq!(
                parse_duration_nanos(text),
                nanos.map_err(str::to_string),
                "{text}"
            );
        }
    }

    #[test]
    fn json_go_reads_is_read_here_too() {
        for (raw, read) in [
            (&b"plain"[..], "plain"),
            (br"\ud83d\ude00", r"\ud83d\ude00"),
            (br"\ud83d!", r"\ufffd!"),
            (br"\ude00\ud83d\u0041", r"\ufffd\ufffd\u0041"),
            (br"\\ud83d", r"\\ud83d"),
            (b"a\xffb", "a�b"),
            (b"a\xe2\x82b", "a��b"),
        ] {
            assert_eq!(tolerant_json(raw), read);
        }
    }

    #[test]
    fn text_is_quoted_as_go_does() {
        for (text, quoted) in [
            ("a \"b\" \\", r#""a \"b\" \\""#),
            ("\n\t\x07\0\x7f", r#""\n\t\a\x00\x7f""#),
            ("é—😀", "\"é—😀\""),
            ("\u{a0}\u{200b}\u{e000}", r#""\u00a0\u200b\ue000""#),
            ("\u{10ffff}", r#""\U0010ffff""#),
        ] {
            assert_eq!(quote(text), quoted);
        }
    }

    #[test]
    fn values_are_named_as_go_does() {
        for (value, named) in [
            (r#""x""#, "string (x)"),
            ("5", "float64 (5)"),
            ("1e20", "float64 (1e+20)"),
            ("1.5e21", "float64 (1.5e+21)"),
            ("100000", "float64 (100000)"),
            ("1234567", "float64 (1.234567e+06)"),
            ("0.00001", "float64 (1e-05)"),
            ("0.0001", "float64 (0.0001)"),
            ("true", "bool (true)"),
            (r#"[1, "a b", null]"#, "[]interface {} ([1 a b <nil>])"),
            (
                r#"{"b": 1, "a": {}}"#,
                "map[string]interface {} (map[a:map[] b:1])",
            ),
        ] {
            assert_eq!(type_and_value(&serde_json::from_str(value).unwrap()), named);
        }
    }

    #[test]
    fn times_of_any_year_are_read_and_written() {
        for (text, stored) in [
            (
                "2026-12-23T13:05:21Z",
                Some("2026-12-23T13:05:21.000000000Z"),
            ),
            (
                "2026-12-23T13:05:21.25+02:00",
                Some("2026-12-23T11:05:21.250000000Z"),
            ),
            (
                "1969-12-31T23:59:59.9Z",
                Some("1969-12-31T23:59:59.900000000Z"),
            ),
            (
                "0001-01-01T00:00:00Z",
                Some("0001-01-01T00:00:00.000000000Z"),
            ),
            (
                "2024-02-29T00:00:00Z",
                Some("2024-02-29T00:00:00.000000000Z"),
            ),
            (
                "2026-04-15T9:30:00Z",
                Some("2026-04-15T09:30:00.000000000Z"),
            ),
            (
                "0000-01-01T00:00:00+02:00",
                Some("-0001-12-31T22:00:00.000000000Z"),
            ),
            ("2023-02-29T00:00:00Z", None),
            ("2026-12-23 13:05:21Z", None),
            ("2026-12-23T24:00:00Z", None),
            ("2026-12-23T13:05:21", None),
            ("2026-12-23T13:05:21.Z", None),
            ("yesterday", None),
        ] {
            assert_eq!(
                parse_rfc3339(text).map(sortable).as_deref(),
                stored,
                "{text}"
            );
        }
        assert_eq!(sortable(zero_time()), "0001-01-01T00:00:00.000000000Z");
    }

    #[test]
    fn stored_json_escapes_what_gos_does() {
        assert_eq!(json(&"<a&b>é").unwrap(), r#""\u003ca\u0026b\u003eé""#);
    }
}
