use attn_rt::golang::quote;

const DIGITS: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyz";
const BASE: usize = DIGITS.len();

fn digit_at(key: &str, at: usize, or: usize) -> usize {
    key.as_bytes().get(at).map_or(or, |digit| {
        let value = DIGITS.iter().position(|known| known == digit);
        value.unwrap_or_else(|| panic!("rankkey: {} holds a character no key has", quote(key)))
    })
}

/// A key between two others. An empty one leaves its side open.
pub fn between(a: &str, b: &str) -> Result<String, String> {
    if !a.is_empty() && !b.is_empty() && a >= b {
        return Err(format!(
            "rankkey: empty interval: a={} must be < b={}",
            quote(a),
            quote(b)
        ));
    }
    let mut open = b.is_empty();
    let mut key = String::new();
    for at in 0.. {
        let low = digit_at(a, at, 0);
        let high = if open { BASE } else { digit_at(b, at, BASE) };
        if high >= low + 2 {
            key.push(char::from(DIGITS[(low + high) / 2]));
            break;
        }
        key.push(char::from(DIGITS[low]));
        open |= low != high;
    }
    Ok(key)
}

pub fn seed(count: usize) -> Vec<String> {
    let mut keys = vec![String::new(); count];
    seed_range(&mut keys, "", "");
    keys
}

fn seed_range(keys: &mut [String], low: &str, high: &str) {
    if keys.is_empty() {
        return;
    }
    let (before, rest) = keys.split_at_mut(keys.len() / 2);
    let (middle, after) = rest.split_at_mut(1);
    middle[0] = between(low, high).expect("a range that is split has room");
    seed_range(before, low, &middle[0]);
    seed_range(after, &middle[0], high);
}

pub fn after(max: &str) -> String {
    between(max, "").expect("an open side has room")
}
