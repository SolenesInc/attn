const MEGABYTE: u64 = 1_000_000;
const TENTH_OF_A_GIGABYTE: u64 = 100_000_000;

const UNITS: [(&str, f64); 3] = [("mb", 1e6), ("gb", 1e9), ("tb", 1e12)];

/// The whole bytes of an amount with a unit, such as 60GB, 1.5 gb or 400 MB.
pub fn parse_size(raw: &str) -> Option<f64> {
    let text = raw.trim().to_ascii_lowercase();
    let split = |(unit, scale)| Some((text.strip_suffix(unit)?.trim_end(), scale));
    let (amount, scale) = UNITS.into_iter().find_map(split)?;
    if !amount.starts_with(|c: char| c.is_ascii_digit()) {
        return None;
    }
    let bytes = amount.parse::<f64>().ok()? * scale;
    bytes.is_finite().then_some(bytes.round())
}

/// A size as people read it, and never more than it is, so that a limit named in it can be asked for.
pub fn said(bytes: u64) -> String {
    match bytes {
        0..1_000_000_000 => megabytes(bytes / MEGABYTE),
        _ => tenths_of_gigabytes(bytes / TENTH_OF_A_GIGABYTE),
    }
}

/// A size as people read it, and never less than it is.
pub fn said_at_least(bytes: u64) -> String {
    match bytes {
        0..1_000_000_000 => megabytes(bytes.div_ceil(MEGABYTE)),
        _ => tenths_of_gigabytes(bytes.div_ceil(TENTH_OF_A_GIGABYTE)),
    }
}

fn megabytes(count: u64) -> String {
    format!("{count} MB")
}

fn tenths_of_gigabytes(count: u64) -> String {
    format!("{} GB", count as f64 / 10.0)
}
