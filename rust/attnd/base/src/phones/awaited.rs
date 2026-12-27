use sha2::{Digest, Sha256};

/// What follows the name of a picture in the name of its copy for phones.
pub const PHONE_PICTURE_SUFFIX: &str = ".phone.jpg";

pub fn token_hash(token: &str) -> String {
    let digest = Sha256::digest(token.as_bytes());
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}
