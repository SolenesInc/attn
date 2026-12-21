use std::ptr::{self, NonNull};

use objc2_core_foundation::{CFBoolean, CFData, CFDictionary, CFRetained, CFString, CFType};

use super::Secret;

const ACCOUNT: &str = "Chrome";

const FOUND: i32 = 0;
const CANCELED: i32 = -128;
const REFUSED: i32 = -25293;
const NOT_FOUND: i32 = -25300;
const NO_PROMPT: i32 = -25308;

#[link(name = "Security", kind = "framework")]
unsafe extern "C" {
    static kSecClass: &'static CFString;
    static kSecClassGenericPassword: &'static CFString;
    static kSecAttrService: &'static CFString;
    static kSecAttrAccount: &'static CFString;
    static kSecReturnData: &'static CFString;
    fn SecItemCopyMatching(query: &CFDictionary, result: *mut *const CFType) -> i32;
}

/// The password Chrome keeps in the Keychain under `service`. macOS asks the person first, so
/// this waits as long as they take.
pub(super) fn password(service: &str) -> Result<Secret, String> {
    let (service, account) = (CFString::from_str(service), CFString::from_str(ACCOUNT));
    let mut found: *const CFType = ptr::null();
    // SAFETY: the query's keys and values are the types SecItemCopyMatching documents, and it
    // fills `found` with an object the caller owns when it answers FOUND.
    let status = unsafe {
        let query = CFDictionary::<CFString, CFType>::from_slices(
            &[kSecClass, kSecAttrService, kSecAttrAccount, kSecReturnData],
            &[
                kSecClassGenericPassword.as_ref(),
                service.as_ref(),
                account.as_ref(),
                CFBoolean::new(true).as_ref(),
            ],
        );
        SecItemCopyMatching(query.as_opaque(), &mut found)
    };
    if status != FOUND {
        return Err(refusal(status));
    }
    // SAFETY: a found item's data is a CFData this function owns.
    let data = NonNull::new(found.cast_mut())
        .map(|found| unsafe { CFRetained::from_raw(found) })
        .and_then(|found| found.downcast::<CFData>().ok())
        .ok_or("The Keychain answered with no password for Chrome.")?;
    Ok(Secret::new(data.to_vec()))
}

fn refusal(status: i32) -> String {
    match status {
        CANCELED | REFUSED => {
            "macOS did not let attn use Chrome's Keychain entry, so nothing was imported.".into()
        }
        NOT_FOUND => "The Keychain has no entry for Chrome, so its cookies cannot be read.".into(),
        NO_PROMPT => {
            "macOS could not ask you about Chrome's Keychain entry. Unlock this Mac and try again."
                .into()
        }
        status => format!("The Keychain did not give attn Chrome's entry (error {status})."),
    }
}
