use attn_protocol::go_values::{ID_ALPHABET, ID_BODY_LEN};

pub fn new(prefix: &str) -> String {
    let digits = ID_ALPHABET.as_bytes();
    let body = attn_rt::random::bytes(ID_BODY_LEN as usize);
    let body = body.iter().map(|b| digits[*b as usize % digits.len()]);
    prefix.chars().chain(body.map(char::from)).collect()
}
