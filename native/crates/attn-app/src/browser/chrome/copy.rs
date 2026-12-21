use std::sync::Arc;

use super::super::host::{self, Heard, with_host};
use super::super::keychain::{self, Refusal};
use super::{Chrome, ChromeProfile, NO_CHROME, Source, reader};

const ACCOUNT: &str = "Chrome";
const NOT_STARTED: &str = "Chromium did not start, so nothing was imported.";

impl Chrome {
    pub fn at(source: Source) -> Chrome {
        let service = source.keychain_service;
        Chrome {
            folder: source.folder,
            key: Arc::new(move || keychain::password(&service, ACCOUNT).map_err(refused)),
            away: Arc::new(|work| {
                std::thread::spawn(move || {
                    let then = work();
                    dispatch2::DispatchQueue::main().exec_async(move || {
                        then();
                        super::super::mac::wake();
                    });
                });
            }),
        }
    }
}

fn refused(refusal: Refusal) -> String {
    match refusal {
        Refusal::Denied => {
            "macOS did not let attn use Chrome's Keychain entry, so nothing was imported.".into()
        }
        Refusal::NoEntry => {
            "The Keychain has no entry for Chrome, so its cookies cannot be read.".into()
        }
        Refusal::NoPrompt => {
            "macOS could not ask you about Chrome's Keychain entry. Unlock this Mac and try again."
                .into()
        }
        Refusal::Failed(status) => {
            format!("The Keychain did not give attn Chrome's entry (error {status}).")
        }
    }
}

/// The profiles of the person's Google Chrome that hold cookies.
pub fn profiles() -> Result<Vec<ChromeProfile>, String> {
    reader::profiles(&host::chrome().ok_or(NO_CHROME)?.folder)
}

/// Lists the sites with cookies in Chrome's profile `from`, for the attn profile `profile`,
/// but those that had expired by `now_ms`.
pub fn read_sites(profile: &str, from: &ChromeProfile, now_ms: i64) -> Result<(), String> {
    let chrome = host::chrome().ok_or(NO_CHROME)?;
    let (profile, from) = (profile.to_owned(), from.folder.clone());
    let folder = chrome.folder.clone();
    (chrome.away)(Box::new(move || {
        let result = reader::sites(&folder.join(&from), now_ms);
        Box::new(move || {
            host::hear(Heard::ChromeSites {
                profile,
                from,
                result,
            });
        })
    }));
    Ok(())
}

/// Copies the cookies of `sites` from Chrome's profile `from` into the Chromium profile of the
/// attn profile `profile`. Asks for Chrome's password, which macOS lets the person refuse.
pub fn import(profile: &str, from: &str, sites: Vec<String>, now_ms: i64) -> Result<(), String> {
    let chrome = host::chrome().ok_or(NO_CHROME)?;
    let (profile, from) = (profile.to_owned(), chrome.folder.join(from));
    let key = chrome.key.clone();
    (chrome.away)(Box::new(move || {
        let read = key().and_then(|password| reader::cookies(&from, &password, &sites, now_ms));
        Box::new(move || {
            let refused = match read {
                Ok(cookies) => {
                    let mut taken = false;
                    with_host(|host| taken = host.add_cookies(&profile, cookies));
                    (!taken).then(|| NOT_STARTED.to_owned())
                }
                Err(why) => Some(why),
            };
            if let Some(why) = refused {
                host::hear(Heard::ChromeImported {
                    profile,
                    result: Err(why),
                });
            }
        })
    }));
    Ok(())
}
