use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap};

use attn_client::TileKey;
use block2::RcBlock;
use cef::sys::{
    cef_media_access_permission_types_t as Media, cef_permission_request_types_t as Prompt,
};
use cef::{
    Browser, CefString, ImplBrowser, ImplFrame, ImplMediaAccessCallback,
    ImplPermissionPromptCallback, MediaAccessCallback, PermissionPromptCallback,
    PermissionRequestResult,
};
use objc2::runtime::Bool;
use objc2_av_foundation::{
    AVAuthorizationStatus, AVCaptureDevice, AVMediaType, AVMediaTypeAudio, AVMediaTypeVideo,
};

use super::super::Heard;
use super::super::mac::tell;
use super::super::permissions::{Capture, Devices, MacRefusal, Question, Wish};
use super::downloads;
use super::pages::Owner;
use super::run;

enum Reply {
    Media(MediaAccessCallback, u32),
    Prompt(PermissionPromptCallback, u64),
}

struct Asked {
    browser: i32,
    question: Question,
    reply: Reply,
}

thread_local! {
    static ASKED: RefCell<BTreeMap<u64, Asked>> = const { RefCell::new(BTreeMap::new()) };
    static NEXT: Cell<u64> = const { Cell::new(0) };
    static CAPTURING: RefCell<HashMap<i32, Capture>> = RefCell::new(HashMap::new());
}

const CAMERA: u32 = Media::CEF_MEDIA_PERMISSION_DEVICE_VIDEO_CAPTURE as u32;
const MICROPHONE: u32 = Media::CEF_MEDIA_PERMISSION_DEVICE_AUDIO_CAPTURE as u32;
const SEVERAL_FILES: u32 = Prompt::CEF_PERMISSION_TYPE_MULTIPLE_DOWNLOADS as u32;

/// A web address's origin, or none for an address that has none, such as `about:blank`.
fn origin(url: &str) -> Option<String> {
    let (scheme, rest) = url.split_once("://")?;
    let host = rest.split(['/', '?', '#']).next()?;
    let host = host.rsplit_once('@').map_or(host, |(_, host)| host);
    (!host.is_empty()).then(|| format!("{scheme}://{host}"))
}

/// The origin of the page in the browser's main frame. A window a page opened with no address of
/// its own has none.
fn page_origin(browser: &Browser) -> Option<String> {
    origin(&CefString::from(&browser.main_frame()?.url()).to_string())
}

fn ask(
    owner: Owner,
    browser: &Browser,
    framed: bool,
    site: &str,
    wish: Wish,
    reply: Reply,
) -> bool {
    let (Some((profile, _, tile)), Some(site)) = (owner.tile(), origin(site)) else {
        return false;
    };
    let id = NEXT.replace(NEXT.get() + 1);
    let question = Question {
        id,
        profile,
        tile,
        inside: match page_origin(browser) {
            Some(page) => (page != site).then_some(page),
            None => framed.then(|| "a blank page".to_owned()),
        },
        site,
        wish,
    };
    let asked = Asked {
        browser: browser.identifier(),
        question: question.clone(),
        reply,
    };
    ASKED.with_borrow_mut(|all| all.insert(id, asked));
    tell(Heard::Asked(question));
    true
}

/// A page asks for the camera, the microphone or the screen. attn has no picker for the screen, so
/// that one is refused.
pub(super) fn media(
    owner: Owner,
    browser: &Browser,
    framed: bool,
    site: &str,
    wanted: u32,
    callback: &MediaAccessCallback,
) {
    let devices = Devices {
        camera: wanted & CAMERA != 0,
        microphone: wanted & MICROPHONE != 0,
    };
    let reply = Reply::Media(callback.clone(), wanted);
    if wanted & !(CAMERA | MICROPHONE) != 0
        || !devices.any()
        || !ask(owner, browser, framed, site, Wish::Capture(devices), reply)
    {
        callback.cancel();
    }
}

/// Chromium's other questions. Only the one about several files has an answer in attn; a page that
/// asks anything else, such as to send notifications, hears no at once and may ask again.
pub(super) fn prompt(
    owner: Owner,
    browser: &Browser,
    id: u64,
    site: &str,
    wanted: u32,
    callback: &PermissionPromptCallback,
) {
    let reply = Reply::Prompt(callback.clone(), id);
    if wanted != SEVERAL_FILES || !ask(owner, browser, false, site, Wish::SeveralFiles, reply) {
        callback.cont(PermissionRequestResult::DISMISS);
    }
}

pub(super) fn prompt_gone(browser: &Browser, prompt: u64) {
    let browser = browser.identifier();
    withdraw(|asked| {
        asked.browser == browser && matches!(asked.reply, Reply::Prompt(_, id) if id == prompt)
    });
}

fn withdraw(gone: impl Fn(&Asked) -> bool) -> Vec<Asked> {
    let gone: Vec<Asked> = ASKED.with_borrow_mut(|all| {
        all.extract_if(.., |_, asked| gone(asked))
            .map(|(_, asked)| asked)
            .collect()
    });
    for asked in &gone {
        tell(Heard::Unasked {
            id: asked.question.id,
        });
    }
    gone
}

/// The browser's page is gone: the person left it, it crashed or its browser closes. What it asked
/// counts as refused, and it captures nothing more.
pub(super) fn left(browser: &Browser) {
    let tab = browser.identifier();
    for asked in withdraw(|asked| asked.browser == tab) {
        asked.reply.refuse();
    }
    ended(tab);
}

impl Reply {
    fn refuse(&self) {
        match self {
            Reply::Media(callback, _) => callback.cancel(),
            Reply::Prompt(callback, _) => callback.cont(PermissionRequestResult::DISMISS),
        }
    }
}

/// The person's answer, or the one they gave for the site before.
pub(super) fn answer(id: u64, allowed: bool) {
    let Some(wish) = ASKED.with_borrow(|all| Some(all.get(&id)?.question.wish)) else {
        return;
    };
    if allowed && let Wish::Capture(devices) = wish {
        for (wanted, kind) in [(devices.microphone, audio()), (devices.camera, video())] {
            if wanted && !mac_allows(id, kind) {
                return;
            }
        }
    }
    let Some(asked) = ASKED.with_borrow_mut(|all| all.remove(&id)) else {
        return;
    };
    match &asked.reply {
        reply if !allowed => reply.refuse(),
        Reply::Media(callback, wanted) => {
            callback.cont(*wanted);
            if let Wish::Capture(devices) = wish {
                granted(asked.browser, asked.question, devices);
            }
        }
        Reply::Prompt(callback, _) => {
            if wish == Wish::SeveralFiles {
                downloads::note_input_id(asked.browser);
            }
            callback.cont(PermissionRequestResult::ACCEPT);
        }
    }
}

fn audio() -> &'static AVMediaType {
    // SAFETY: a constant of a framework this binary links.
    unsafe { AVMediaTypeAudio }.expect("AVFoundation names audio")
}

fn video() -> &'static AVMediaType {
    // SAFETY: as `audio`.
    unsafe { AVMediaTypeVideo }.expect("AVFoundation names video")
}

/// Whether macOS lets attn use the device. When macOS has not asked the person yet, it does so
/// now, and the request goes on with their answer.
fn mac_allows(id: u64, kind: &'static AVMediaType) -> bool {
    // SAFETY: `kind` is audio or video, the two kinds these calls take.
    match unsafe { AVCaptureDevice::authorizationStatusForMediaType(kind) } {
        AVAuthorizationStatus::Authorized => true,
        AVAuthorizationStatus::NotDetermined => {
            let answered = RcBlock::new(move |granted: Bool| {
                let granted = granted.as_bool();
                run::after(0.0, move || {
                    if granted {
                        answer(id, true);
                    } else {
                        mac_refused(id);
                    }
                });
            });
            // SAFETY: as above; AVFoundation copies the block, and calls it once on its own queue.
            unsafe {
                AVCaptureDevice::requestAccessForMediaType_completionHandler(kind, &answered)
            };
            false
        }
        _ => {
            mac_refused(id);
            false
        }
    }
}

fn mac_refused(id: u64) {
    let Some(asked) = ASKED.with_borrow_mut(|all| all.remove(&id)) else {
        return;
    };
    asked.reply.refuse();
    let Wish::Capture(wanted) = asked.question.wish else {
        return;
    };
    // SAFETY: as `mac_allows`.
    let refused = |kind| {
        let status = unsafe { AVCaptureDevice::authorizationStatusForMediaType(kind) };
        status == AVAuthorizationStatus::Denied || status == AVAuthorizationStatus::Restricted
    };
    tell(Heard::MacRefused(MacRefusal {
        tile: asked.question.tile,
        site: asked.question.site,
        devices: Devices {
            camera: wanted.camera && refused(video()),
            microphone: wanted.microphone && refused(audio()),
        },
    }));
}

/// Which devices Chromium says the page in a browser has on now.
pub(super) fn capturing(browser: &Browser, tile: Option<TileKey>, devices: Devices) {
    let tab = browser.identifier();
    if !devices.any() {
        return ended(tab);
    }
    if let Some(tile) = tile {
        let site = CAPTURING
            .with_borrow(|all| all.get(&tab).map(|capture| capture.site.clone()))
            .or_else(|| page_origin(browser))
            .unwrap_or_else(|| "This page".into());
        captures(Capture {
            tab,
            tile,
            site,
            devices,
        });
    }
}

/// The page got what it asked for. CEF 158 reports no capture in a browser once a page that had
/// stopped one of its two streams was left, so attn shows what it granted without waiting for a
/// report, until Chromium says that it ended or the page goes.
fn granted(tab: i32, question: Question, wanted: Devices) {
    let on = CAPTURING.with_borrow(|all| all.get(&tab).map(|capture| capture.devices));
    let on = on.unwrap_or_default();
    captures(Capture {
        tab,
        tile: question.tile,
        site: question.inside.unwrap_or(question.site),
        devices: Devices {
            camera: on.camera || wanted.camera,
            microphone: on.microphone || wanted.microphone,
        },
    });
}

fn captures(capture: Capture) {
    CAPTURING.with_borrow_mut(|all| all.insert(capture.tab, capture.clone()));
    tell(Heard::Captures(capture));
}

fn ended(tab: i32) {
    if let Some(mut capture) = CAPTURING.with_borrow_mut(|all| all.remove(&tab)) {
        capture.devices = Devices::default();
        tell(Heard::Captures(capture));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_origin_names_the_host_a_page_came_from_and_nothing_else_in_its_address() {
        for (url, want) in [
            (
                "https://app.slack.com/client/T1?x=1#y",
                Some("https://app.slack.com"),
            ),
            (
                "https://bank.example@evil.example/",
                Some("https://evil.example"),
            ),
            ("http://localhost:8765", Some("http://localhost:8765")),
            ("about:blank", None),
        ] {
            assert_eq!(origin(url).as_deref(), want, "{url}");
        }
    }
}
