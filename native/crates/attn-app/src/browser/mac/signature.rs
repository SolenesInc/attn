use std::ffi::c_void;
use std::ptr::{self, NonNull};

use objc2_core_foundation::{CFData, CFDictionary, CFRetained, CFString, CFType};

const SEQUENCE: u8 = 0x30;
const BIT_STRING: u8 = 0x03;

#[link(name = "Security", kind = "framework")]
unsafe extern "C" {
    static kSecAttrKeyType: &'static CFString;
    static kSecAttrKeyTypeRSA: &'static CFString;
    static kSecAttrKeyClass: &'static CFString;
    static kSecAttrKeyClassPublic: &'static CFString;
    static kSecKeyAlgorithmRSASignatureDigestPKCS1v15SHA256: &'static CFString;
    fn SecKeyCreateWithData(
        key: &CFData,
        attributes: &CFDictionary,
        error: *mut *mut c_void,
    ) -> Option<NonNull<CFType>>;
    fn SecKeyVerifySignature(
        key: &CFType,
        algorithm: &CFString,
        signed: &CFData,
        signature: &CFData,
        error: *mut *mut c_void,
    ) -> u8;
}

/// Whether `signature` is the RSA PKCS #1 v1.5 signature of the SHA-256 `digest` by the public
/// key in `spki`, a DER SubjectPublicKeyInfo.
pub(in crate::browser) fn rsa_signed(spki: &[u8], signature: &[u8], digest: &[u8; 32]) -> bool {
    let Some(key) = subject_public_key(spki) else {
        return false;
    };
    unsafe {
        let attributes = CFDictionary::<CFString, CFString>::from_slices(
            &[kSecAttrKeyType, kSecAttrKeyClass],
            &[kSecAttrKeyTypeRSA, kSecAttrKeyClassPublic],
        );
        let Some(key) = SecKeyCreateWithData(
            &CFData::from_bytes(key),
            attributes.as_opaque(),
            ptr::null_mut(),
        ) else {
            return false;
        };
        let key = CFRetained::from_raw(key);
        SecKeyVerifySignature(
            &key,
            kSecKeyAlgorithmRSASignatureDigestPKCS1v15SHA256,
            &CFData::from_bytes(digest),
            &CFData::from_bytes(signature),
            ptr::null_mut(),
        ) != 0
    }
}

fn subject_public_key(spki: &[u8]) -> Option<&[u8]> {
    let (info, _) = der(spki, SEQUENCE)?;
    let (_algorithm, rest) = der(info, SEQUENCE)?;
    let (bits, _) = der(rest, BIT_STRING)?;
    bits.strip_prefix(&[0])
}

fn der(bytes: &[u8], tag: u8) -> Option<(&[u8], &[u8])> {
    let (&found, rest) = bytes.split_first()?;
    let (&first, rest) = rest.split_first()?;
    if found != tag {
        return None;
    }
    if first < 0x80 {
        return rest.split_at_checked(usize::from(first));
    }
    let count = usize::from(first & 0x7f);
    if !(1..=4).contains(&count) {
        return None;
    }
    let (digits, rest) = rest.split_at_checked(count)?;
    let length = digits
        .iter()
        .fold(0, |n, &digit| n << 8 | usize::from(digit));
    rest.split_at_checked(length)
}
