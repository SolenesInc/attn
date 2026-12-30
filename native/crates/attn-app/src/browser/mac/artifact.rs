#![expect(
    non_snake_case,
    reason = "Objective-C delegate methods in define_class! use camelCase selector names"
)]

use std::cell::{Cell, RefCell};

use block2::{DynBlock, RcBlock};
use objc2::runtime::AnyObject;
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::OnceLock;

use objc2::rc::Retained;
use objc2::runtime::{NSObjectProtocol, ProtocolObject};
use objc2::{
    AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, Message, define_class, msg_send,
};
use objc2_foundation::{NSData, NSDictionary, NSHTTPURLResponse, NSObject, NSString, ns_string};
use objc2_web_kit::{
    WKContentWorld, WKNavigationAction, WKNavigationActionPolicy, WKNavigationType,
    WKScriptMessage, WKScriptMessageHandler, WKScriptMessageHandlerWithReply, WKURLSchemeHandler,
    WKURLSchemeTask, WKUserContentController, WKUserScript, WKUserScriptInjectionTime, WKWebView,
    WKWebViewConfiguration, WKWebsiteDataStore,
};

use super::{Heard, PageView, tell};
use crate::browser::{PageId, Pick, PickLayer, Proposal, Proposed};

const PICK_JS: &str = include_str!("pick.js");
const PICK_WORLD: &str = "attn-artifact-comments";
const PICKS: &str = "attnArtifactPick";
const ANSWER_JS: &str = include_str!("answer.js");
const ANSWERS: &str = "attnArtifactAnswer";
const MALFORMED: &str =
    "window.attn.answer takes {question, choice} or {question, text}, each a string";
use crate::artifact;

static DAEMON: OnceLock<String> = OnceLock::new();

type Task = Retained<ProtocolObject<dyn WKURLSchemeTask>>;

thread_local! {
    static CONFIG: RefCell<Option<Kept>> = const { RefCell::new(None) };
    /// The loads the handler started and WebKit has not stopped, by the number each started as.
    static TASKS: RefCell<HashMap<u64, Task>> = RefCell::new(HashMap::new());
    static STARTED: Cell<u64> = const { Cell::new(0) };
    static ASKED: RefCell<HashMap<PageId, String>> = RefCell::new(HashMap::new());
    /// The `window.attn.answer` calls the app has not settled, by the number each was told as.
    static REPLIES: RefCell<HashMap<u64, Reply>> = RefCell::new(HashMap::new());
    static PROPOSED: Cell<u64> = const { Cell::new(0) };
}

type Reply = RcBlock<dyn Fn(*mut AnyObject, *mut NSString)>;

pub(super) fn use_daemon(daemon: String) {
    let _ = DAEMON.set(daemon);
}

struct Kept {
    config: Retained<WKWebViewConfiguration>,
    _bytes: Retained<ArtifactBytes>,
    _picks: Retained<ArtifactPicks>,
    _answers: Retained<ArtifactAnswers>,
}

pub(super) fn config(mtm: MainThreadMarker) -> Retained<WKWebViewConfiguration> {
    CONFIG.with_borrow_mut(|slot| {
        let kept = slot.get_or_insert_with(|| {
            let config = unsafe { WKWebViewConfiguration::new(mtm) };
            let bytes = ArtifactBytes::new(mtm);
            let picks = ArtifactPicks::new(mtm);
            let answers = ArtifactAnswers::new(mtm);
            let world = pick_world(mtm);
            let page = unsafe { WKContentWorld::pageWorld(mtm) };
            unsafe {
                config.setWebsiteDataStore(&WKWebsiteDataStore::nonPersistentDataStore(mtm));
                config.setURLSchemeHandler_forURLScheme(
                    Some(ProtocolObject::from_ref(&*bytes)),
                    &NSString::from_str(artifact::SCHEME),
                );
                let scripts = config.userContentController();
                scripts.addUserScript(
                    &WKUserScript::initWithSource_injectionTime_forMainFrameOnly_inContentWorld(
                        WKUserScript::alloc(mtm),
                        &NSString::from_str(PICK_JS),
                        WKUserScriptInjectionTime::AtDocumentStart,
                        true,
                        &world,
                    ),
                );
                scripts.addScriptMessageHandler_contentWorld_name(
                    ProtocolObject::from_ref(&*picks),
                    &world,
                    &NSString::from_str(PICKS),
                );
                scripts.addUserScript(
                    &WKUserScript::initWithSource_injectionTime_forMainFrameOnly_inContentWorld(
                        WKUserScript::alloc(mtm),
                        &NSString::from_str(ANSWER_JS),
                        WKUserScriptInjectionTime::AtDocumentStart,
                        true,
                        &page,
                    ),
                );
                scripts.addScriptMessageHandlerWithReply_contentWorld_name(
                    ProtocolObject::from_ref(&*answers),
                    &page,
                    &NSString::from_str(ANSWERS),
                );
            }
            Kept {
                config,
                _bytes: bytes,
                _picks: picks,
                _answers: answers,
            }
        });
        kept.config.clone()
    })
}

fn pick_world(mtm: MainThreadMarker) -> Retained<WKContentWorld> {
    unsafe { WKContentWorld::worldWithName(&NSString::from_str(PICK_WORLD), mtm) }
}

pub(super) fn pick(web: &WKWebView, layer: PickLayer, mtm: MainThreadMarker) {
    let call = match layer {
        PickLayer::Off => "window.__attnPick?.set('off')",
        PickLayer::Armed => "window.__attnPick?.set('armed')",
        PickLayer::Marked => "window.__attnPick?.set('marked')",
        PickLayer::Held => "window.__attnPick?.set('held')",
    };
    unsafe {
        web.callAsyncJavaScript_arguments_inFrame_inContentWorld_completionHandler(
            &NSString::from_str(call),
            None,
            None,
            &pick_world(mtm),
            None,
        );
    }
}

#[derive(serde::Deserialize)]
#[serde(untagged)]
enum Said {
    Loaded {
        #[serde(rename = "loaded")]
        _loaded: bool,
    },
    Picked {
        pick: Reported,
    },
}

#[derive(serde::Deserialize)]
struct Reported {
    text: String,
    path: String,
    rect: [i64; 4],
    window: [i64; 2],
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "AttnArtifactPicks"]
    struct ArtifactPicks;

    unsafe impl NSObjectProtocol for ArtifactPicks {}

    unsafe impl WKScriptMessageHandler for ArtifactPicks {
        #[unsafe(method(userContentController:didReceiveScriptMessage:))]
        fn heard(&self, _pages: &WKUserContentController, message: &WKScriptMessage) {
            let body = unsafe { message.body() };
            let Some(said) = body.downcast_ref::<NSString>().map(NSString::to_string) else {
                return;
            };
            let Ok(said) = serde_json::from_str::<Said>(&said) else {
                return;
            };
            let Some(web) = (unsafe { message.webView() }) else {
                return;
            };
            let Ok(web) = web.downcast::<PageView>() else {
                return;
            };
            let page = web.ivars().page.clone();
            tell(match said {
                Said::Loaded { .. } => Heard::PickLayerLoaded { page },
                Said::Picked { pick } => Heard::Picked {
                    page,
                    pick: Pick {
                        text: pick.text,
                        path: pick.path,
                        rect: pick.rect,
                        window: pick.window,
                    },
                },
            });
        }
    }
);

impl ArtifactPicks {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        unsafe { msg_send![Self::alloc(mtm), init] }
    }
}

#[derive(serde::Deserialize)]
struct Answered {
    question: String,
    choice: Option<String>,
    text: Option<String>,
}

fn proposal(said: &str) -> Option<Proposal> {
    let answered = serde_json::from_str::<Answered>(said).ok()?;
    let answer = match (answered.choice, answered.text) {
        (Some(choice), None) => Proposed::Choice(choice),
        (None, Some(text)) => Proposed::Text(text),
        _ => return None,
    };
    Some(Proposal {
        question: answered.question,
        answer,
    })
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "AttnArtifactAnswers"]
    struct ArtifactAnswers;

    unsafe impl NSObjectProtocol for ArtifactAnswers {}

    unsafe impl WKScriptMessageHandlerWithReply for ArtifactAnswers {
        #[unsafe(method(userContentController:didReceiveScriptMessage:replyHandler:))]
        fn heard(
            &self,
            _pages: &WKUserContentController,
            message: &WKScriptMessage,
            reply: &DynBlock<dyn Fn(*mut AnyObject, *mut NSString)>,
        ) {
            let said = unsafe { message.body() }
                .downcast_ref::<NSString>()
                .map(NSString::to_string);
            let Some(proposal) = said.as_deref().and_then(proposal) else {
                return settle(&reply.copy(), Err(MALFORMED.to_owned()));
            };
            let page = (unsafe { message.webView() })
                .and_then(|web| web.downcast::<PageView>().ok())
                .map(|web| web.ivars().page.clone());
            let Some(page) = page else {
                return settle(&reply.copy(), Err("the page is gone".to_owned()));
            };
            let url = text_of(unsafe { message.frameInfo().request().URL() }).unwrap_or_default();
            let n = PROPOSED.get() + 1;
            PROPOSED.set(n);
            REPLIES.with_borrow_mut(|replies| replies.insert(n, reply.copy()));
            tell(Heard::Proposed {
                page,
                url,
                proposal,
                reply: n,
            });
        }
    }
);

impl ArtifactAnswers {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        unsafe { msg_send![Self::alloc(mtm), init] }
    }
}

pub(super) fn reply(n: u64, outcome: Result<(), String>) {
    if let Some(reply) = REPLIES.with_borrow_mut(|replies| replies.remove(&n)) {
        settle(&reply, outcome);
    }
}

fn settle(reply: &Reply, outcome: Result<(), String>) {
    match outcome {
        Ok(()) => reply.call((std::ptr::null_mut(), std::ptr::null_mut())),
        Err(why) => {
            let why = NSString::from_str(&why);
            reply.call((std::ptr::null_mut(), Retained::as_ptr(&why).cast_mut()));
        }
    }
}

pub(super) fn asked(page: &PageId, url: &str) {
    if let Some(artifact) = artifact::page(url) {
        ASKED.with_borrow_mut(|asked| asked.insert(page.clone(), artifact.id));
    }
}

pub(super) fn closed(page: &PageId) {
    ASKED.with_borrow_mut(|asked| asked.remove(page));
}

pub(super) fn is_artifact_view(web: &WKWebView) -> bool {
    let scheme = NSString::from_str(artifact::SCHEME);
    unsafe { web.configuration().urlSchemeHandlerForURLScheme(&scheme) }.is_some()
}

fn text_of(url: Option<Retained<objc2_foundation::NSURL>>) -> Option<String> {
    url.and_then(|url| url.absoluteString())
        .map(|url| url.to_string())
}

pub(super) fn decide(
    web: &WKWebView,
    action: &WKNavigationAction,
) -> Option<WKNavigationActionPolicy> {
    if !is_artifact_view(web) {
        return None;
    }
    let to = text_of(unsafe { action.request() }.URL()).unwrap_or_default();
    let main = unsafe { action.targetFrame() }.is_some_and(|frame| unsafe { frame.isMainFrame() });
    let id_of = |url: &str| artifact::page(url).map(|page| page.id);
    let to_id = id_of(&to);
    let from_id = text_of(unsafe { web.URL() }).and_then(|from| id_of(&from));
    let asked = (web.downcast_ref::<PageView>())
        .and_then(|web| ASKED.with_borrow(|asked| asked.get(&web.ivars().page).cloned()));
    let own = to_id.is_some() && (to_id == from_id || to_id == asked);
    if main && own {
        return Some(WKNavigationActionPolicy::Allow);
    }
    let pressed = unsafe { action.navigationType() } == WKNavigationType::LinkActivated;
    if pressed && crate::browser::is_web_url(&to) {
        tell(Heard::OpenExternal { url: to });
    }
    Some(WKNavigationActionPolicy::Cancel)
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "AttnArtifactBytes"]
    struct ArtifactBytes;

    unsafe impl NSObjectProtocol for ArtifactBytes {}

    unsafe impl WKURLSchemeHandler for ArtifactBytes {
        #[unsafe(method(webView:startURLSchemeTask:))]
        fn webView_startURLSchemeTask(
            &self,
            web: &WKWebView,
            task: &ProtocolObject<dyn WKURLSchemeTask>,
        ) {
            let page = web
                .downcast_ref::<PageView>()
                .map(|web| web.ivars().page.clone());
            start(page, task);
        }

        #[unsafe(method(webView:stopURLSchemeTask:))]
        fn webView_stopURLSchemeTask(
            &self,
            _web: &WKWebView,
            task: &ProtocolObject<dyn WKURLSchemeTask>,
        ) {
            TASKS.with_borrow_mut(|tasks| tasks.retain(|_, held| !std::ptr::eq(&**held, task)));
        }
    }
);

impl ArtifactBytes {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        unsafe { msg_send![Self::alloc(mtm), init] }
    }
}

struct Answer {
    status: i16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Answer {
    fn header(&self, name: &str) -> Option<&str> {
        (self.headers.iter())
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }
}

fn start(page: Option<PageId>, task: &ProtocolObject<dyn WKURLSchemeTask>) {
    let request = unsafe { task.request() };
    let url = text_of(request.URL()).unwrap_or_default();
    let main = text_of(request.mainDocumentURL()).is_some_and(|main| main == url);
    let n = STARTED.get() + 1;
    STARTED.set(n);
    TASKS.with_borrow_mut(|tasks| tasks.insert(n, task.retain()));
    let daemon = DAEMON.get().cloned();
    let asking = url.clone();
    let spawned = std::thread::Builder::new()
        .name("artifact-bytes".into())
        .spawn(move || {
            let answer = fetch(daemon.as_deref(), &asking);
            dispatch2::DispatchQueue::main()
                .exec_async(move || finish(n, page.as_ref(), &asking, main, answer));
        });
    if let Err(why) = spawned {
        finish(n, None, &url, main, Err(why.to_string()));
    }
}

fn fetch(daemon: Option<&str>, url: &str) -> Result<Answer, String> {
    let page = artifact::page(url).ok_or("not an artifact's address")?;
    let daemon = daemon.ok_or("the app has no daemon")?;
    let (_, port) = daemon
        .rsplit_once(':')
        .ok_or("the daemon's address has no port")?;
    let rest = &url[artifact::SCHEME.len() + "://".len() + page.id.len()..];
    let path = rest
        .split('#')
        .next()
        .filter(|p| !p.is_empty())
        .unwrap_or("/");
    if !artifact::serves(path) {
        return Err(format!("{path} is not a version of the artifact"));
    }
    let mut socket = TcpStream::connect(daemon).map_err(|why| why.to_string())?;
    let request = format!(
        "GET {path} HTTP/1.0\r\nHost: {}.localhost:{port}\r\n\r\n",
        page.id
    );
    socket
        .write_all(request.as_bytes())
        .map_err(|why| why.to_string())?;
    let mut all = Vec::new();
    socket
        .read_to_end(&mut all)
        .map_err(|why| why.to_string())?;
    let end =
        (all.windows(4).position(|w| w == b"\r\n\r\n")).ok_or("the daemon's answer ended early")?;
    let head = String::from_utf8_lossy(&all[..end]).into_owned();
    let mut lines = head.split("\r\n");
    let status = (lines.next())
        .and_then(|line| line.split(' ').nth(1))
        .and_then(|status| status.parse().ok())
        .ok_or("the daemon's answer has no status")?;
    let headers = lines
        .filter_map(|line| line.split_once(':'))
        .map(|(name, value)| (name.trim().to_ascii_lowercase(), value.trim().to_owned()))
        .collect();
    Ok(Answer {
        status,
        headers,
        body: all[end + 4..].to_vec(),
    })
}

fn finish(n: u64, page: Option<&PageId>, url: &str, main: bool, answer: Result<Answer, String>) {
    let Some(task) = TASKS.with_borrow_mut(|tasks| tasks.remove(&n)) else {
        return;
    };
    let answer = match answer {
        Ok(answer) if answer.status == 200 => {
            let version = answer
                .header("attn-artifact-version")
                .and_then(|v| v.parse().ok());
            if let (Some(version), Some(page)) = (version.filter(|_| main), page) {
                tell(Heard::Served {
                    page: page.clone(),
                    url: url.to_owned(),
                    version,
                });
            }
            answer
        }
        Ok(answer) => refusal(&answer),
        Err(why) => said(&format!("The daemon did not answer: {why}")),
    };
    let Some(address) = (unsafe { task.request() }).URL() else {
        return;
    };
    let kept = ["content-type", "content-security-policy"];
    let pairs: Vec<(Retained<NSString>, Retained<NSString>)> = (answer.headers.iter())
        .filter(|(name, _)| kept.contains(&name.as_str()))
        .map(|(name, value)| (NSString::from_str(name), NSString::from_str(value)))
        .collect();
    let names: Vec<&NSString> = pairs.iter().map(|(name, _)| &**name).collect();
    let values: Vec<&NSString> = pairs.iter().map(|(_, value)| &**value).collect();
    let fields = NSDictionary::from_slices(&names, &values);
    let Some(response) = NSHTTPURLResponse::initWithURL_statusCode_HTTPVersion_headerFields(
        NSHTTPURLResponse::alloc(),
        &address,
        isize::from(answer.status),
        Some(ns_string!("HTTP/1.1")),
        Some(&fields),
    ) else {
        return;
    };
    unsafe {
        task.didReceiveResponse(&response);
        task.didReceiveData(&NSData::with_bytes(&answer.body));
        task.didFinish();
    }
}

fn refusal(answer: &Answer) -> Answer {
    let daemon_said = String::from_utf8_lossy(&answer.body).trim().to_owned();
    match answer.status {
        410 => said("This artifact was withdrawn."),
        404 => said(&format!(
            "Artifacts are off, or the daemon knows no such artifact: {daemon_said}"
        )),
        status => said(&format!(
            "The daemon could not serve this artifact ({status}): {daemon_said}"
        )),
    }
}

fn said(words: &str) -> Answer {
    let words = words
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    let body = format!(
        "<!doctype html><meta charset=utf-8><meta name=color-scheme content=\"light dark\"><body style=\"font: 13px -apple-system, sans-serif; margin: 24px\"><p>{words}</p>"
    );
    Answer {
        status: 200,
        headers: vec![
            ("content-type".into(), "text/html; charset=utf-8".into()),
            (
                "content-security-policy".into(),
                "default-src 'none'; style-src 'unsafe-inline'".into(),
            ),
        ],
        body: body.into_bytes(),
    }
}
