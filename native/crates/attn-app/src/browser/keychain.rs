use std::ptr::{self, NonNull};

use objc2_core_foundation::{CFBoolean, CFData, CFDictionary, CFRetained, CFString, CFType};

use super::chrome::Secret;

const FOUND: i32 = 0;

/// Why the Keychain gave no password.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Refusal {
    Denied,
    NoEntry,
    NoPrompt,
    Failed(i32),
}

impl Refusal {
    fn of(status: i32) -> Refusal {
        match status {
            -128 | -25293 => Refusal::Denied,
            -25300 => Refusal::NoEntry,
            -25308 => Refusal::NoPrompt,
            status => Refusal::Failed(status),
        }
    }
}

#[link(name = "Security", kind = "framework")]
unsafe extern "C" {
    static kSecClass: &'static CFString;
    static kSecClassGenericPassword: &'static CFString;
    static kSecAttrService: &'static CFString;
    static kSecAttrAccount: &'static CFString;
    static kSecReturnData: &'static CFString;
    static kSecValueData: &'static CFString;
    fn SecItemCopyMatching(query: &CFDictionary, result: *mut *const CFType) -> i32;
    fn SecItemAdd(item: &CFDictionary, result: *mut *const CFType) -> i32;
    fn SecKeychainSetUserInteractionAllowed(allowed: u8) -> i32;
}

/// The password the Keychain keeps under `service` and `account`. macOS asks the person first
/// when another program made the entry, so this waits as long as they take.
pub(super) fn password(service: &str, account: &str) -> Result<Secret, Refusal> {
    let (service, account) = (CFString::from_str(service), CFString::from_str(account));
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
        return Err(Refusal::of(status));
    }
    // SAFETY: a found item's data is a CFData this function owns.
    let data = NonNull::new(found.cast_mut())
        .map(|found| unsafe { CFRetained::from_raw(found) })
        .and_then(|found| found.downcast::<CFData>().ok())
        .ok_or(Refusal::NoEntry)?;
    Ok(Secret::new(data.to_vec()))
}

/// As [`password`], but refused where macOS would ask the person. The query's own
/// `kSecUseAuthenticationUIFail` does not stop the login Keychain's prompt (measured, macOS 27).
pub(super) fn password_unasked(service: &str, account: &str) -> Result<Secret, Refusal> {
    // SAFETY: a process-wide switch that takes a Boolean.
    unsafe { SecKeychainSetUserInteractionAllowed(0) };
    let found = password(service, account);
    // SAFETY: as above.
    unsafe { SecKeychainSetUserInteractionAllowed(1) };
    found
}

/// Makes the entry `service` and `account`, which only this program reads without asking.
pub(super) fn add(service: &str, account: &str, password: &Secret) -> Result<(), Refusal> {
    let (service, account) = (CFString::from_str(service), CFString::from_str(account));
    let data = CFData::from_bytes(password.reveal());
    // SAFETY: the item's keys and values are the types SecItemAdd documents, and a null result
    // asks for none.
    let status = unsafe {
        let item = CFDictionary::<CFString, CFType>::from_slices(
            &[kSecClass, kSecAttrService, kSecAttrAccount, kSecValueData],
            &[
                kSecClassGenericPassword.as_ref(),
                service.as_ref(),
                account.as_ref(),
                data.as_ref(),
            ],
        );
        SecItemAdd(item.as_opaque(), ptr::null_mut())
    };
    if status == FOUND {
        Ok(())
    } else {
        Err(Refusal::of(status))
    }
}
