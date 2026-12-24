//! Go's time.Parse of an RFC 3339 time, as time.Time reads one from JSON, with the words of its errors.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

const LAYOUT: &str = "2006-01-02T15:04:05Z07:00";

pub(crate) fn parse_rfc3339(value: &[u8]) -> Result<SystemTime, String> {
    Parsing { value, rest: value }.time()
}

/// A time that was formatted, with a year before 1 written as Go writes it.
pub(crate) fn four_digit_year(mut formatted: String) -> String {
    if formatted.starts_with('-') {
        formatted.insert(1, '0');
    }
    formatted
}

struct Parsing<'a> {
    value: &'a [u8],
    rest: &'a [u8],
}

impl Parsing<'_> {
    fn cannot(&self, element: &str) -> String {
        format!(
            "parsing time {} as {}: cannot parse {} as {}",
            quote(self.value),
            quote(LAYOUT.as_bytes()),
            quote(self.rest),
            quote(element.as_bytes())
        )
    }

    fn refused(&self, why: &str) -> String {
        format!("parsing time {}: {why}", quote(self.value))
    }

    fn mark(&mut self, mark: u8) -> Result<(), String> {
        match self.rest.split_first() {
            Some((&first, rest)) if first == mark => {
                self.rest = rest;
                Ok(())
            }
            _ => Err(self.cannot(&char::from(mark).to_string())),
        }
    }

    fn number(&mut self, element: &str, fixed: bool) -> Result<i64, String> {
        let width = self.rest.iter().take(2).take_while(|b| b.is_ascii_digit());
        let width = width.count();
        if width == 0 || fixed && width != 2 {
            return Err(self.cannot(element));
        }
        let number = digits(&self.rest[..width]);
        self.rest = &self.rest[width..];
        Ok(number)
    }

    fn time(mut self) -> Result<SystemTime, String> {
        if self.rest.len() < 4 || !self.rest[..4].iter().all(u8::is_ascii_digit) {
            return Err(self.cannot("2006"));
        }
        let year = digits(&self.rest[..4]);
        self.rest = &self.rest[4..];
        self.mark(b'-')?;
        let month = self.number("01", true)?;
        if !(1..=12).contains(&month) {
            return Err(self.refused("month out of range"));
        }
        self.mark(b'-')?;
        let day = self.number("02", true)?;
        self.mark(b'T')?;
        let hour = self.number("15", false)?;
        if hour >= 24 {
            return Err(self.refused("hour out of range"));
        }
        self.mark(b':')?;
        let minute = self.number("04", true)?;
        if minute >= 60 {
            return Err(self.refused("minute out of range"));
        }
        self.mark(b':')?;
        let second = self.number("05", true)?;
        if second >= 60 {
            return Err(self.refused("second out of range"));
        }
        let nanos = self.fraction();
        let offset = self.zone()?;
        if !self.rest.is_empty() {
            return Err(self.refused(&format!("extra text: {}", quote(self.rest))));
        }
        let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
        let days_in_month = match month {
            2 if leap => 29,
            2 => 28,
            4 | 6 | 9 | 11 => 30,
            _ => 31,
        };
        if day < 1 || day > days_in_month {
            return Err(self.refused("day out of range"));
        }
        let shifted = if month <= 2 { year - 1 } else { year };
        let era = shifted.div_euclid(400);
        let of_era = shifted - era * 400;
        let of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
        let days = era * 146_097 + of_era * 365 + of_era / 4 - of_era / 100 + of_year - 719_468;
        let seconds = days * 86_400 + hour * 3600 + minute * 60 + second - offset;
        let whole = Duration::from_secs(seconds.unsigned_abs());
        let at = if seconds < 0 {
            UNIX_EPOCH - whole
        } else {
            UNIX_EPOCH + whole
        };
        Ok(at + Duration::from_nanos(nanos))
    }

    fn fraction(&mut self) -> u64 {
        let [b'.' | b',', first, ..] = self.rest else {
            return 0;
        };
        if !first.is_ascii_digit() {
            return 0;
        }
        let digits = self.rest[1..].iter().take_while(|b| b.is_ascii_digit());
        let width = digits.count();
        let mut nanos = 0;
        for place in 0..9 {
            let digit = self.rest[1..1 + width].get(place);
            nanos = nanos * 10 + digit.map_or(0, |b| u64::from(b - b'0'));
        }
        self.rest = &self.rest[1 + width..];
        nanos
    }

    fn zone(&mut self) -> Result<i64, String> {
        if let Some(rest) = self.rest.strip_prefix(b"Z") {
            self.rest = rest;
            return Ok(0);
        }
        if self.rest.len() < 6 || self.rest[3] != b':' {
            return Err(self.cannot("Z07:00"));
        }
        let two = |at: usize| {
            let pair = &self.rest[at..at + 2];
            pair.iter().all(u8::is_ascii_digit).then(|| digits(pair))
        };
        let hours = two(1);
        let minutes = hours.and_then(|_| two(4));
        if minutes.is_some_and(|minutes| minutes > 60) {
            return Err(self.refused("time zone offset minute out of range"));
        }
        if hours.is_some_and(|hours| hours > 24) {
            return Err(self.refused("time zone offset hour out of range"));
        }
        let (Some(hours), Some(minutes), sign @ (b'+' | b'-')) = (hours, minutes, self.rest[0])
        else {
            return Err(self.cannot("Z07:00"));
        };
        self.rest = &self.rest[6..];
        let east = hours * 3600 + minutes * 60;
        Ok(if sign == b'-' { -east } else { east })
    }
}

fn digits(text: &[u8]) -> i64 {
    text.iter()
        .fold(0, |number, b| number * 10 + i64::from(b - b'0'))
}

fn quote(text: &[u8]) -> String {
    let mut quoted = String::from('"');
    for &byte in text {
        match byte {
            b'"' | b'\\' => quoted.extend(['\\', char::from(byte)]),
            b' '..=0x7f => quoted.push(char::from(byte)),
            _ => quoted.push_str(&format!("\\x{byte:02x}")),
        }
    }
    quoted.push('"');
    quoted
}
