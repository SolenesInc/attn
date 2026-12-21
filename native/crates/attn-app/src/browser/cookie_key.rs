use std::ffi::c_void;

use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

use super::chrome::Secret;

const ROUNDS: u32 = 1003;
const KEY_BYTES: usize = 16;
const IV: [u8; 16] = [b' '; 16];
const DECRYPT: u32 = 1;
const ENCRYPT: u32 = 0;

/// How Chromium on macOS marks and salts what it encrypts: one way for a browser that keeps its
/// data in its default folder, another for one that was given a folder.
pub(super) struct Scheme {
    pub tag: &'static [u8],
    salt: &'static [u8],
}

pub(super) const DEFAULT_FOLDER: Scheme = Scheme {
    tag: b"v10",
    salt: b"saltysalt",
};
pub(super) const GIVEN_FOLDER: Scheme = Scheme {
    tag: b"v11",
    salt: b"pepper",
};

/// The key Chromium derives from a Keychain password.
pub(super) struct CookieKey {
    scheme: Scheme,
    key: Zeroizing<[u8; KEY_BYTES]>,
}

impl CookieKey {
    pub(super) fn derived(password: &Secret, scheme: Scheme) -> Option<CookieKey> {
        const PBKDF2: u32 = 2;
        const HMAC_SHA1: u32 = 1;
        let mut key = Zeroizing::new([0; KEY_BYTES]);
        let password = password.reveal();
        // SAFETY: each pointer goes with the length of its own buffer.
        let status = unsafe {
            CCKeyDerivationPBKDF(
                PBKDF2,
                password.as_ptr(),
                password.len(),
                scheme.salt.as_ptr(),
                scheme.salt.len(),
                HMAC_SHA1,
                ROUNDS,
                key.as_mut_ptr(),
                key.len(),
            )
        };
        (status == 0).then_some(CookieKey { scheme, key })
    }

    pub(super) fn open(&self, sealed: &[u8]) -> Option<Zeroizing<Vec<u8>>> {
        self.crypt(DECRYPT, sealed.strip_prefix(self.scheme.tag)?)
    }

    pub(super) fn seal(&self, plain: &[u8]) -> Option<Vec<u8>> {
        let sealed = self.crypt(ENCRYPT, plain)?;
        Some([self.scheme.tag, sealed.as_slice()].concat())
    }

    fn crypt(&self, operation: u32, from: &[u8]) -> Option<Zeroizing<Vec<u8>>> {
        const AES: u32 = 0;
        const PKCS7: u32 = 1;
        let mut to = Zeroizing::new(vec![0; from.len() + IV.len()]);
        let mut moved = 0;
        // SAFETY: each pointer goes with the length of its own buffer, and the IV is one AES block.
        let status = unsafe {
            CCCrypt(
                operation,
                AES,
                PKCS7,
                self.key.as_ptr().cast(),
                self.key.len(),
                IV.as_ptr().cast(),
                from.as_ptr().cast(),
                from.len(),
                to.as_mut_ptr().cast(),
                to.len(),
                &mut moved,
            )
        };
        to.truncate(moved);
        (status == 0).then_some(to)
    }
}

/// The value inside an opened cookie of `host_key`, which starts with the SHA-256 of its host.
/// None when the cookie was opened with another key, or moved from another host.
pub(super) fn value_for<'a>(opened: &'a [u8], host_key: &str) -> Option<&'a [u8]> {
    opened.strip_prefix(Sha256::digest(host_key).as_slice())
}

unsafe extern "C" {
    fn CCKeyDerivationPBKDF(
        algorithm: u32,
        password: *const u8,
        password_length: usize,
        salt: *const u8,
        salt_length: usize,
        prf: u32,
        rounds: u32,
        key: *mut u8,
        key_length: usize,
    ) -> i32;
    fn CCCrypt(
        operation: u32,
        algorithm: u32,
        options: u32,
        key: *const c_void,
        key_length: usize,
        iv: *const c_void,
        from: *const c_void,
        from_length: usize,
        to: *mut c_void,
        to_length: usize,
        moved: *mut usize,
    ) -> i32;
}
