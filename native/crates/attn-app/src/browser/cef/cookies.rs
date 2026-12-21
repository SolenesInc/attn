use std::sync::{Arc, Mutex};

use cef::rc::Rc as _;
use cef::{
    Basetime, CefString, CompletionCallback, Cookie, CookieManager, CookiePriority, CookieSameSite,
    ImplCompletionCallback, ImplCookieManager, ImplSetCookieCallback, SetCookieCallback,
    WrapCompletionCallback, WrapSetCookieCallback, wrap_completion_callback,
    wrap_set_cookie_callback,
};

use super::super::Heard;
use super::super::chrome::{ChromeCookie, Copied, Priority, SameSite, SiteCookies};
use super::super::mac::tell;

struct Tally {
    profile: String,
    fared: Vec<Copied>,
    left: usize,
}

handler! { wrap_set_cookie_callback!
    struct Set {
        store: CookieManager,
        tally: Arc<Mutex<Tally>>,
        site: usize,
    }

    impl SetCookieCallback {
        fn on_complete(&self, success: std::os::raw::c_int) {
            fared(&self.store, &self.tally, self.site, success == 1);
        }
    }
}

handler! { wrap_completion_callback!
    struct Saved {
        tally: Arc<Mutex<Tally>>,
    }

    impl CompletionCallback {
        fn on_complete(&self) {
            tell_fared(&self.tally);
        }
    }
}

/// Sets each cookie in a profile's store, saves the store, and tells the app how each site's
/// fared.
pub(super) fn add(store: Option<CookieManager>, profile: String, sites: Vec<SiteCookies>) {
    let Some(store) = store else {
        return tell(Heard::ChromeImported {
            profile,
            result: Err("Chromium has no cookies for this profile.".into()),
        });
    };
    let tally = Arc::new(Mutex::new(Tally {
        profile,
        fared: sites.iter().map(|site| site.fared.clone()).collect(),
        left: sites.iter().map(|site| site.cookies.len()).sum(),
    }));
    if tally.lock().unwrap().left == 0 {
        return tell_fared(&tally);
    }
    for (site, cookies) in sites.into_iter().map(|site| site.cookies).enumerate() {
        for cookie in cookies {
            let mut done = Set::new(store.clone(), tally.clone(), site);
            let url = CefString::from(cookie.url.as_str());
            if store.set_cookie(Some(&url), Some(&of(&cookie)), Some(&mut done)) != 1 {
                fared(&store, &tally, site, false);
            }
        }
    }
}

fn fared(store: &CookieManager, tally: &Arc<Mutex<Tally>>, site: usize, set: bool) {
    let last = {
        let mut tally = tally.lock().unwrap();
        let copied = &mut tally.fared[site];
        if set {
            copied.copied += 1;
        } else {
            copied.refused += 1;
        }
        tally.left -= 1;
        tally.left == 0
    };
    if last && store.flush_store(Some(&mut Saved::new(tally.clone()))) != 1 {
        tell_fared(tally);
    }
}

fn tell_fared(tally: &Arc<Mutex<Tally>>) {
    let tally = tally.lock().unwrap();
    tell(Heard::ChromeImported {
        profile: tally.profile.clone(),
        result: Ok(tally.fared.clone()),
    });
}

fn of(cookie: &ChromeCookie) -> Cookie {
    let value = String::from_utf8_lossy(cookie.value.reveal());
    Cookie {
        name: CefString::from(cookie.name.as_str()),
        value: CefString::from(value.as_ref()),
        domain: CefString::from(cookie.domain.as_deref().unwrap_or_default()),
        path: CefString::from(cookie.path.as_str()),
        secure: cookie.secure.into(),
        httponly: cookie.http_only.into(),
        has_expires: cookie.expires.is_some().into(),
        expires: Basetime {
            val: cookie.expires.unwrap_or_default(),
        },
        same_site: match cookie.same_site {
            SameSite::Unspecified => CookieSameSite::UNSPECIFIED,
            SameSite::None => CookieSameSite::NO_RESTRICTION,
            SameSite::Lax => CookieSameSite::LAX_MODE,
            SameSite::Strict => CookieSameSite::STRICT_MODE,
        },
        priority: match cookie.priority {
            Priority::Low => CookiePriority::LOW,
            Priority::Medium => CookiePriority::MEDIUM,
            Priority::High => CookiePriority::HIGH,
        },
        ..Default::default()
    }
}
