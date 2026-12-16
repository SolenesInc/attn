//! Spike: Chromium (CEF) pages inside attn's app, on attn's application object and run loop.

#![cfg(target_os = "macos")]

mod app;
mod pump;

use std::cell::RefCell;
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub use cef;
use cef::*;
pub use pump::work_count;

pub struct Options {
    pub cache_root: PathBuf,
    pub switches: Vec<(String, Option<String>)>,
    pub remote_debugging_port: u16,
    pub log_file: Option<PathBuf>,
}

thread_local! {
    static READY: RefCell<Option<Vec<Box<dyn FnOnce()>>>> = const { RefCell::new(Some(Vec::new())) };
}

pub fn epoch_ms() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0)
}

/// The bundle's Frameworks folder, where the framework and the helper apps live.
fn frameworks() -> Result<(PathBuf, String), String> {
    let exe = std::env::current_exe().map_err(|e| format!("no executable path: {e}"))?;
    let name = exe
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or("executable has no name")?
        .to_owned();
    let contents = exe
        .parent()
        .and_then(Path::parent)
        .ok_or("executable is not in a bundle")?;
    Ok((contents.join("Frameworks"), name))
}

pub fn framework_present() -> bool {
    frameworks()
        .map(|(dir, _)| dir.join("Chromium Embedded Framework.framework").exists())
        .unwrap_or(false)
}

/// Loads the framework from the bundle, teaches the application object CEF's protocol, and
/// starts CEF on the main run loop. With Chromium's own pump, CEF starts from the run loop
/// shortly after this returns; `when_ready` runs work once it has. Call on the main thread.
pub fn start(options: Options) -> Result<(), String> {
    let mtm = objc2::MainThreadMarker::new().ok_or("not on the main thread")?;
    let (frameworks, name) = frameworks()?;
    let library =
        frameworks.join("Chromium Embedded Framework.framework/Chromium Embedded Framework");
    if !library.exists() {
        return Err(format!("no framework at {}", library.display()));
    }
    let loaded = {
        use std::os::unix::ffi::OsStrExt;
        let path = std::ffi::CString::new(library.as_os_str().as_bytes())
            .map_err(|e| format!("framework path: {e}"))?;
        load_library(Some(unsafe { &*path.as_ptr().cast() })) == 1
    };
    if !loaded {
        return Err(format!("cannot load {}", library.display()));
    }
    let _ = api_hash(sys::CEF_API_VERSION_LAST, 0);
    app::adopt(mtm);
    let helper = frameworks.join(format!("{name} Helper.app/Contents/MacOS/{name} Helper"));
    if !helper.exists() {
        return Err(format!("no helper at {}", helper.display()));
    }
    std::fs::create_dir_all(&options.cache_root)
        .map_err(|e| format!("cache root {}: {e}", options.cache_root.display()))?;
    let profile = options.cache_root.join("Default");
    let text = |p: &Path| CefString::from(p.to_string_lossy().as_ref());
    let settings = Settings {
        no_sandbox: 1,
        external_message_pump: i32::from(!pump::native()),
        root_cache_path: text(&options.cache_root),
        cache_path: text(&profile),
        persist_session_cookies: 1,
        remote_debugging_port: i32::from(options.remote_debugging_port),
        log_file: options.log_file.as_deref().map(text).unwrap_or_default(),
        log_severity: LogSeverity::WARNING,
        ..Default::default()
    };
    let switches = options.switches;
    let initialize = move || {
        let args = args::Args::new();
        let mut app = AttnApp::new(switches);
        let started = initialize(
            Some(args.as_main_args()),
            Some(&settings),
            Some(&mut app),
            std::ptr::null_mut(),
        );
        if started != 1 {
            eprintln!("attn-cef: CefInitialize failed ({started})");
        }
        started == 1
    };
    if pump::native() {
        pump::run_nested(initialize);
        return Ok(());
    }
    if initialize() {
        Ok(())
    } else {
        Err("CefInitialize failed".into())
    }
}

/// Runs `f` once CEF's context is ready, at once if it is.
pub fn when_ready(f: impl FnOnce() + 'static) {
    let now = READY.with_borrow_mut(|waiting| match waiting {
        Some(list) => {
            list.push(Box::new(f));
            None
        }
        None => Some(f),
    });
    if let Some(f) = now {
        f();
    }
}

fn ready() {
    let waiting = READY.with_borrow_mut(Option::take).unwrap_or_default();
    for f in waiting {
        f();
    }
}

wrap_app! {
    struct AttnApp {
        switches: Vec<(String, Option<String>)>,
    }

    impl App {
        fn on_before_command_line_processing(
            &self,
            process_type: Option<&CefString>,
            command_line: Option<&mut CommandLine>,
        ) {
            let browser = process_type.map(|t| t.to_string().is_empty()).unwrap_or(true);
            let Some(command_line) = command_line.filter(|_| browser) else {
                return;
            };
            for (name, value) in &self.switches {
                let key = CefString::from(name.as_str());
                let Some(value) = value else {
                    command_line.append_switch(Some(&key));
                    continue;
                };
                let held = CefString::from(&command_line.switch_value(Some(&key))).to_string();
                let merged = if name.ends_with("-features") && !held.is_empty() {
                    format!("{held},{value}")
                } else {
                    value.clone()
                };
                command_line.append_switch_with_value(Some(&key), Some(&CefString::from(merged.as_str())));
            }
        }

        fn browser_process_handler(&self) -> Option<BrowserProcessHandler> {
            Some(Pump::new())
        }
    }
}

wrap_browser_process_handler! {
    struct Pump;

    impl BrowserProcessHandler {
        fn on_context_initialized(&self) {
            ready();
        }

        fn on_schedule_message_pump_work(&self, delay_ms: i64) {
            pump::schedule(delay_ms);
        }
    }
}

/// What a page tells its owner.
pub trait PageEvents: 'static {
    fn address(&self, url: String);
    fn title(&self, title: String);
    fn loaded(&self, status: i32);
    fn focused(&self) {}
}

/// A Chromium page as a child view of `parent` (an `NSView`), at `bounds` in `parent`'s
/// coordinates. CEF runs it Alloy style.
pub fn open_child(
    parent: *mut c_void,
    bounds: [i32; 4],
    url: &str,
    events: std::rc::Rc<dyn PageEvents>,
) -> Option<Browser> {
    let info = WindowInfo {
        parent_view: parent,
        bounds: Rect {
            x: bounds[0],
            y: bounds[1],
            width: bounds[2],
            height: bounds[3],
        },
        runtime_style: RuntimeStyle::ALLOY,
        ..Default::default()
    };
    let mut client = PageClient::new(Events(events));
    browser_host_create_browser_sync(
        Some(&info),
        Some(&mut client),
        Some(&CefString::from(url)),
        Some(&BrowserSettings::default()),
        None,
        None,
    )
}

#[derive(Clone)]
struct Events(std::rc::Rc<dyn PageEvents>);
// SAFETY: CEF calls a page's handlers on the browser process's UI thread, which is the main
// thread here; the events never cross threads.
unsafe impl Send for Events {}
unsafe impl Sync for Events {}

wrap_client! {
    struct PageClient {
        events: Events,
    }

    impl Client {
        fn display_handler(&self) -> Option<DisplayHandler> {
            Some(PageDisplay::new(self.events.clone()))
        }

        fn load_handler(&self) -> Option<LoadHandler> {
            Some(PageLoad::new(self.events.clone()))
        }

        fn focus_handler(&self) -> Option<FocusHandler> {
            Some(PageFocus::new(self.events.clone()))
        }

        fn life_span_handler(&self) -> Option<LifeSpanHandler> {
            Some(PageLife::new())
        }
    }
}

wrap_life_span_handler! {
    struct PageLife;

    impl LifeSpanHandler {
        fn do_close(&self, _browser: Option<&mut Browser>) -> ::std::os::raw::c_int {
            1
        }
    }
}

wrap_focus_handler! {
    struct PageFocus {
        events: Events,
    }

    impl FocusHandler {
        fn on_got_focus(&self, _browser: Option<&mut Browser>) {
            self.events.0.focused();
        }
    }
}

wrap_display_handler! {
    struct PageDisplay {
        events: Events,
    }

    impl DisplayHandler {
        fn on_address_change(
            &self,
            _browser: Option<&mut Browser>,
            frame: Option<&mut Frame>,
            url: Option<&CefString>,
        ) {
            if frame.is_some_and(|f| f.is_main() == 1) {
                if let Some(url) = url {
                    self.events.0.address(url.to_string());
                }
            }
        }

        fn on_title_change(&self, _browser: Option<&mut Browser>, title: Option<&CefString>) {
            if let Some(title) = title {
                self.events.0.title(title.to_string());
            }
        }
    }
}

wrap_load_handler! {
    struct PageLoad {
        events: Events,
    }

    impl LoadHandler {
        fn on_load_end(
            &self,
            _browser: Option<&mut Browser>,
            frame: Option<&mut Frame>,
            http_status_code: ::std::os::raw::c_int,
        ) {
            if frame.is_some_and(|f| f.is_main() == 1) {
                self.events.0.loaded(http_status_code);
            }
        }
    }
}
