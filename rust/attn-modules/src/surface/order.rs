use attn_markdown::nested::deep;
use attn_rt::golang::quote;

const DIGITS: &[u8] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";

const SMALLEST_INTEGER: &str = "A00000000000000000000000000";

/// A position that sorts after a and before b, where an empty a is the start and an empty b the end. Positions are David
/// Greenspan's fractional indexes: an integer part whose head letter gives its length, so a position appended at the end
/// stays short, then a fraction.
pub fn between(a: &str, b: &str) -> Result<String, String> {
    for position in [a, b] {
        if !position.is_empty() && !valid_position(position) {
            return Err(format!("position {} is not one attn made", quote(position)));
        }
    }
    if !a.is_empty() && !b.is_empty() && a >= b {
        return Err(format!(
            "position {} does not sort before {}",
            quote(a),
            quote(b)
        ));
    }
    if a.is_empty() {
        if b.is_empty() {
            return Ok("a0".into());
        }
        let (ib, fb) = b.split_at(integer_length(b.as_bytes()[0]));
        if ib == SMALLEST_INTEGER {
            return Ok(format!("{ib}{}", midpoint("", fb)));
        }
        if ib < b {
            return Ok(ib.into());
        }
        return decrement_integer(ib).ok_or_else(|| format!("no position before {}", quote(b)));
    }
    let (ia, fa) = a.split_at(integer_length(a.as_bytes()[0]));
    if b.is_empty() {
        return Ok(increment_integer(ia).unwrap_or_else(|| format!("{ia}{}", midpoint(fa, ""))));
    }
    let (ib, fb) = b.split_at(integer_length(b.as_bytes()[0]));
    if ia == ib {
        return Ok(format!("{ia}{}", midpoint(fa, fb)));
    }
    let next = increment_integer(ia).ok_or_else(|| format!("no position after {}", quote(a)))?;
    if next.as_str() < b {
        return Ok(next);
    }
    Ok(format!("{ia}{}", midpoint(fa, "")))
}

/// n positions in order between a and b, each as short as a balanced split allows.
pub fn spread(a: &str, b: &str, n: usize) -> Result<Vec<String>, String> {
    if n == 0 {
        return Ok(Vec::new());
    }
    if n == 1 {
        return Ok(vec![between(a, b)?]);
    }
    if b.is_empty() || a.is_empty() {
        let upward = b.is_empty();
        let mut at = if upward { a } else { b }.to_string();
        let mut out = Vec::with_capacity(n);
        for _ in 0..n {
            at = if upward {
                between(&at, "")?
            } else {
                between("", &at)?
            };
            out.push(at.clone());
        }
        if !upward {
            out.reverse();
        }
        return Ok(out);
    }
    let mid = n / 2;
    let c = between(a, b)?;
    let mut out = spread(a, &c, mid)?;
    let after = spread(&c, b, n - mid - 1)?;
    out.push(c);
    out.extend(after);
    Ok(out)
}

fn digit(at: u8) -> char {
    char::from(at)
}

fn index(digit: u8) -> Option<usize> {
    DIGITS.iter().position(|known| *known == digit)
}

fn midpoint(a: &str, b: &str) -> String {
    let (ab, bb) = (a.as_bytes(), b.as_bytes());
    let mut shared = 0;
    while shared < bb.len() && ab.get(shared).copied().unwrap_or(DIGITS[0]) == bb[shared] {
        shared += 1;
    }
    if shared > 0 {
        return deep(|| {
            format!(
                "{}{}",
                &b[..shared],
                midpoint(tail(a, shared), &b[shared..])
            )
        });
    }
    let low = ab.first().and_then(|first| index(*first)).unwrap_or(0);
    let high = bb
        .first()
        .and_then(|first| index(*first))
        .unwrap_or(DIGITS.len());
    if high > low + 1 {
        return digit(DIGITS[(low + high).div_ceil(2)]).into();
    }
    if bb.len() > 1 {
        return b[..1].into();
    }
    deep(|| format!("{}{}", digit(DIGITS[low]), midpoint(tail(a, 1), "")))
}

fn tail(s: &str, n: usize) -> &str {
    s.get(n..).unwrap_or_default()
}

fn integer_length(head: u8) -> usize {
    match head {
        b'a'..=b'z' => usize::from(head - b'a') + 2,
        b'A'..=b'Z' => usize::from(b'Z' - head) + 2,
        _ => 0,
    }
}

fn valid_position(key: &str) -> bool {
    let bytes = key.as_bytes();
    let n = integer_length(bytes[0]);
    if n == 0 || n > bytes.len() || key == SMALLEST_INTEGER {
        return false;
    }
    if !bytes[1..].iter().all(|byte| byte.is_ascii_alphanumeric()) {
        return false;
    }
    bytes.len() == n || bytes[bytes.len() - 1] != b'0'
}

fn step(x: &str, up: bool) -> (u8, Vec<u8>, bool) {
    let (head, mut digits) = (x.as_bytes()[0], x.as_bytes()[1..].to_vec());
    let (last, first) = (DIGITS[DIGITS.len() - 1], DIGITS[0]);
    let (end, wrapped) = if up { (last, first) } else { (first, last) };
    let mut carry = true;
    for place in digits.iter_mut().rev() {
        if *place == end {
            *place = wrapped;
            continue;
        }
        let at = index(*place).unwrap_or_default();
        *place = DIGITS[if up { at + 1 } else { at - 1 }];
        carry = false;
        break;
    }
    (head, digits, carry)
}

fn joined(head: u8, digits: Vec<u8>) -> String {
    std::iter::once(head).chain(digits).map(digit).collect()
}

fn increment_integer(x: &str) -> Option<String> {
    let (head, mut digits, carry) = step(x, true);
    if !carry {
        return Some(joined(head, digits));
    }
    match head {
        b'Z' => return Some(joined(b'a', vec![DIGITS[0]])),
        b'z' => return None,
        _ => {}
    }
    let head = head + 1;
    if head > b'a' {
        digits.push(DIGITS[0]);
    } else {
        digits.pop();
    }
    Some(joined(head, digits))
}

fn decrement_integer(x: &str) -> Option<String> {
    let (head, mut digits, borrow) = step(x, false);
    if !borrow {
        return Some(joined(head, digits));
    }
    let last = DIGITS[DIGITS.len() - 1];
    match head {
        b'a' => return Some(joined(b'Z', vec![last])),
        b'A' => return None,
        _ => {}
    }
    let head = head - 1;
    if head < b'Z' {
        digits.push(last);
    } else {
        digits.pop();
    }
    Some(joined(head, digits))
}
