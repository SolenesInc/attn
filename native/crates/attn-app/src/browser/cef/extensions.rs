use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use cef::rc::{ConvertParam, Rc as _};
use cef::{
    CefString, ImplPreferenceManager, ImplRequestContextHandler, ImplValue, RequestContext,
    RequestContextHandler, WrapRequestContextHandler, wrap_request_context_handler,
};
use parking_lot::Mutex;
use serde_json::Value;

use super::super::Heard;
use super::super::extensions::{
    ExtensionId, drop_unused, folders, gathered, has_own, kept, list_of, settled,
};
use super::super::mac::tell;

const SETTINGS: &str = "extensions.settings";
/// Chromium loads an unpacked extension from a profile's preferences only in developer mode;
/// without it the extension loads disabled (`disable_reasons` 16777216, CEF 158.0.7).
const DEVELOPER_MODE: &str = "extensions.ui.developer_mode";
/// Where 1Password, among others, registers its native-messaging host for Chrome. It writes the
/// same manifest for browsers that are not installed (Erika's Mac, 1Password 8.12).
const CHROME_HOSTS: &str = "Library/Application Support/Google/Chrome/NativeMessagingHosts";
/// Chromium reads the native-messaging hosts of every profile from this folder of its root.
const HOSTS: &str = "NativeMessagingHosts";

/// The profiles whose Chromium context has loaded, so their preferences can be read and set.
pub(super) type Loaded = Arc<Mutex<HashSet<String>>>;

handler! { wrap_request_context_handler!
    pub(super) struct Settle {
        profile: String,
        folder: PathBuf,
        loaded: Loaded,
    }

    impl RequestContextHandler {
        fn on_request_context_initialized(&self, request_context: Option<&mut RequestContext>) {
            self.loaded.lock().insert(self.profile.clone());
            if let Some(context) = request_context
                && settle(context, &self.profile, &self.folder)
            {
                drop_unused(&self.folder);
            }
        }
    }
}

pub(super) fn when_loaded(profile: &str, folder: PathBuf, loaded: Loaded) -> RequestContextHandler {
    Settle::new(profile.to_owned(), folder, loaded)
}

/// Makes the profile's Chromium preferences load the extensions of its list from Chromium's
/// next start, and tells the app whether Chromium took them. True when they already did.
pub(super) fn settle(context: &RequestContext, profile: &str, folder: &Path) -> bool {
    let written = written(context, profile, folder);
    let settled = matches!(written, Ok((_, false)));
    let result = written.map(|(waiting, _)| waiting);
    if let Err(why) = &result {
        eprintln!("attn-app: Chromium did not take profile {profile}'s extensions: {why}");
    }
    tell(Heard::ExtensionsSettled {
        profile: profile.to_owned(),
        result,
    });
    settled
}

/// The extensions that wait for Chromium's next start, and whether the preferences changed.
fn written(
    context: &RequestContext,
    profile: &str,
    at: &Path,
) -> Result<(Vec<ExtensionId>, bool), String> {
    if !has_own(at) && !gathered(at) {
        return Err(
            "the extensions added before could not be copied to the shared list".to_owned(),
        );
    }
    let kept = kept(&list_of(at));
    let settled = settled(&read(context, SETTINGS)?, &kept, &folders(at));
    if let Some(settings) = &settled.settings {
        write(context, SETTINGS, settings)?;
        if settled.lists_another {
            super::run::never_end(profile);
        }
    }
    let developer = Value::Bool(!kept.is_empty());
    if read(context, DEVELOPER_MODE)? != developer {
        write(context, DEVELOPER_MODE, &developer)?;
    }
    Ok((settled.waiting, settled.settings.is_some()))
}

fn read(context: &RequestContext, name: &str) -> Result<Value, String> {
    let mut value = context
        .preference(Some(&CefString::from(name)))
        .ok_or_else(|| format!("Chromium has no preference {name}"))?;
    let text = CefString::from(&cef::write_json(Some(&mut value), Default::default())).to_string();
    serde_json::from_str(&text).map_err(|why| format!("Chromium's {name} is not JSON: {why}"))
}

/// Gives Chromium's own folder the place of the profile whose window was last in front. Chromium
/// keeps that profile's context, also in later runs, so a restart of its browser could not end it.
pub(super) fn forget_last_window() {
    let Some(browser) = cef::preference_manager_get_global() else {
        return;
    };
    if let Err(why) = write(&browser, "profile.last_used", &Value::from("Default")) {
        eprintln!("attn-app: Chromium keeps the profile of its last window: {why}");
    }
}

fn write(to: &impl ImplPreferenceManager, name: &str, value: &Value) -> Result<(), String> {
    let text = CefString::from(value.to_string().as_str());
    let value = cef::parse_json(Some(&text), Default::default())
        .ok_or_else(|| format!("Chromium cannot read the value for {name}"))?;
    let name = CefString::from(name);
    let manager = ImplPreferenceManager::get_raw(to);
    // SAFETY: `to` holds the preference manager while this function runs.
    let set_preference = unsafe { (*manager).set_preference }
        .ok_or_else(|| "Chromium cannot set preferences".to_owned())?;
    // SAFETY: set_preference takes the name, a reference to the value, and an error string it
    // fills on failure. The `cef` crate's wrapper passes no error string for an empty one, which
    // CEF refuses.
    let (set, error) = unsafe {
        value.add_ref();
        let mut error: cef::sys::cef_string_t = std::mem::zeroed();
        let set = set_preference(
            manager,
            ConvertParam::into_raw(&name),
            value.get_raw(),
            &mut error,
        );
        let said = if error.str_.is_null() {
            String::new()
        } else {
            String::from_utf16_lossy(std::slice::from_raw_parts(error.str_, error.length))
        };
        super::library::cef_string_utf16_clear(&mut error);
        (set, said)
    };
    match (set, error) {
        (1, _) => Ok(()),
        (_, error) if error.is_empty() => Err(format!("Chromium refused {name}")),
        (_, error) => Err(error),
    }
}

/// Gives Chromium's profiles the native-messaging hosts installed for Google Chrome, as they
/// are now. Runs before Chromium starts.
pub(super) fn copy_native_hosts(root: &Path) {
    let Some(home) = std::env::home_dir() else {
        return;
    };
    let (from, to) = (home.join(CHROME_HOSTS), root.join(HOSTS));
    let manifests = |folder: &Path| -> Vec<String> {
        std::fs::read_dir(folder)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|entry| entry.file_name().into_string().ok())
            .filter(|name| name.ends_with(".json"))
            .collect()
    };
    let wanted = manifests(&from);
    if let Err(why) = std::fs::create_dir_all(&to) {
        eprintln!("attn-app: cannot make {}: {why}", to.display());
        return;
    }
    for stale in manifests(&to)
        .into_iter()
        .filter(|name| !wanted.contains(name))
    {
        let _ = std::fs::remove_file(to.join(stale));
    }
    for name in wanted {
        let (source, copy) = (from.join(&name), to.join(&name));
        let Ok(bytes) = std::fs::read(&source) else {
            continue;
        };
        if std::fs::read(&copy).ok().as_ref() != Some(&bytes)
            && let Err(why) = std::fs::write(&copy, bytes)
        {
            eprintln!("attn-app: cannot write {}: {why}", copy.display());
        }
    }
}
