/// Defines one of CEF's handlers whose fields every thread may share: CEF calls and drops a
/// handler on its own threads, and the `cef` crate lets one hold anything.
macro_rules! handler {
    ($wrap:ident! $vis:vis struct $name:ident { $($field:ident: $held:ty),* $(,)? } $($rest:tt)*) => {
        const _: () = {
            const fn shared<T: Send + Sync>() {}
            $( shared::<$held>(); )*
        };
        $wrap! { $vis struct $name { $($field: $held),* } $($rest)* }
    };
}

mod agent;
mod app;
mod client;
mod cookies;
mod downloads;
mod extensions;
mod find;
mod input;
mod library;
mod pages;
mod permissions;
mod run;
mod session;
mod window;

pub(super) use run::after;
pub use run::stopped_by_a_panic;

use std::path::{Path, PathBuf};

use cef::rc::Rc as _;
use cef::{
    App, BrowserProcessHandler, CefString, Client, CommandLine, ImplApp, ImplBrowserProcessHandler,
    ImplCommandLine, LogSeverity, Settings, WrapApp, WrapBrowserProcessHandler, wrap_app,
    wrap_browser_process_handler,
};
use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2_app_kit::NSView;

use super::chrome::{Chrome, Source};
use super::{BrowserHost, Chromium, engine, safe_storage};

const LOG: &str = "chromium.log";
const GUARD: &str = "starting";
/// F15: Chromium's own DNS client and media router ask macOS for the local network at launch.
/// The hang watcher wakes every process to feed crash reports attn does not collect. The search
/// engine preconnector connects to the default search engine every 30 s while nothing happens.
/// The code sign clone copies the app into the user's temporary files at each start and attn's
/// quit leaves the copy there: 163 starts left 163. A page hidden for over 5 minutes had its timers
/// cut to 1 tick a minute, which stalls what an agent left running there.
const DISABLED_FEATURES: &str = "IntensiveWakeUpThrottling,AsyncDns,MediaRouter,EnableHangWatcher,PreconnectToSearch,SearchEnginePreconnect2,MacAppCodeSignClone";
/// The stack profiler samples attn's main thread for Chromium's metrics, which attn does not
/// collect. In a window macOS hides, Chromium drew 0 frames in 3 s and an agent's verb failed;
/// with occluded windows kept in the foreground, 186–190 frames, and the verb took 0.05–0.26 s.
/// A window of Chromium's own offers to make attn the default browser, and after a crash to open the
/// last pages again, which attn's tiles do.
const SWITCHES: [&str; 4] = [
    "no-default-browser-check",
    "hide-crash-restore-bubble",
    "disable-stack-profiler",
    "disable-backgrounding-occluded-windows",
];

const MOCK_KEYCHAIN: &str = "use-mock-keychain";
/// Set to `fake`, it gives a test's pages Chromium's own camera and microphone, in a named instance
/// that keeps off the machine's Keychain.
const TEST_CAPTURE: &str = "ATTN_TEST_CAPTURE";
const FAKE_CAPTURE: &str = "use-fake-device-for-media-stream";

/// Where Chromium finds its engine and keeps its data. `keychain_service` names the Keychain entry
/// that holds its cookies' key; without one the cookies sit under a key every Chromium knows.
pub struct Dirs {
    pub frameworks: PathBuf,
    pub profiles: PathBuf,
    pub chrome: Option<Source>,
    pub keychain_service: Option<String>,
}

pub(super) fn chromium(content: Retained<NSView>, dirs: Dirs) -> Chromium {
    Chromium {
        framework: dirs.frameworks.join(engine::FRAMEWORK),
        profiles: dirs.profiles.clone(),
        guard: dirs.profiles.join(GUARD),
        chrome: dirs.chrome.clone().map(Chrome::at),
        ready: Box::new({
            let (service, profiles) = (dirs.keychain_service.clone(), dirs.profiles.clone());
            move || service.map_or(Ok(()), |service| safe_storage::ready(&service, &profiles))
        }),
        start: Box::new(move || start(content, dirs)),
    }
}

fn start(content: Retained<NSView>, dirs: Dirs) -> Result<Box<dyn BrowserHost>, String> {
    let mtm = MainThreadMarker::new().ok_or("CEF starts on the main thread")?;
    let helper = helper(&dirs.frameworks)?;
    if !helper.exists() {
        return Err("this build of attn has no Chromium helpers".into());
    }
    let framework = dirs.frameworks.join(engine::FRAMEWORK);
    let api_version = engine::api_version().ok_or("engine.lock names no api_version")?;
    library::load(&framework, api_version)?;
    app::adopt(mtm);
    std::fs::create_dir_all(&dirs.profiles)
        .map_err(|why| format!("cannot make {}: {why}", dirs.profiles.display()))?;
    super::extensions::sweep(&dirs.profiles);
    extensions::copy_native_hosts(&dirs.profiles);
    let settings = Settings {
        framework_dir_path: text(&framework),
        root_cache_path: text(&dirs.profiles),
        persist_session_cookies: 1,
        command_line_args_disabled: 1,
        log_file: text(&dirs.profiles.join(LOG)),
        log_severity: LogSeverity::WARNING,
        keychain_service_name: CefString::from(
            dirs.keychain_service.as_deref().unwrap_or_default(),
        ),
        keychain_account_name: CefString::from(safe_storage::ACCOUNT),
        ..Default::default()
    };
    let host = pages::ChromiumHost::new(content, mtm, dirs.profiles.clone());
    let mock_keychain = dirs.keychain_service.is_none();
    let initialize = move || {
        let args = cef::args::Args::new();
        let mut app = AttnApp::new(mock_keychain);
        let started = cef::initialize(
            Some(args.as_main_args()),
            Some(&settings),
            Some(&mut app),
            std::ptr::null_mut(),
        ) == 1;
        if !started {
            eprintln!("attn-app: Chromium did not start");
        }
        started
    };
    run::start(
        dirs.profiles.join(GUARD),
        initialize,
        host.quitting(),
        host.cookie_flush(),
    );
    Ok(Box::new(host))
}

fn helper(frameworks: &Path) -> Result<PathBuf, String> {
    let exe = std::env::current_exe().map_err(|why| format!("no executable path: {why}"))?;
    let name = exe
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or("the executable has no name")?;
    Ok(frameworks.join(format!("{name} Helper.app")))
}

fn text(path: &Path) -> CefString {
    CefString::from(path.to_string_lossy().as_ref())
}

fn switch(line: &CommandLine, name: &str) -> String {
    CefString::from(&line.switch_value(Some(&CefString::from(name)))).to_string()
}

handler! { wrap_app!
    struct AttnApp {
        mock_keychain: bool,
    }

    impl App {
        fn on_before_command_line_processing(
            &self,
            process_type: Option<&CefString>,
            command_line: Option<&mut CommandLine>,
        ) {
            let browser = process_type.is_none_or(|kind| kind.to_string().is_empty());
            let Some(line) = command_line.filter(|_| browser) else {
                return;
            };
            let mock = self.mock_keychain.then_some(MOCK_KEYCHAIN);
            let fake = std::env::var_os(TEST_CAPTURE).is_some_and(|capture| capture == "fake");
            let capture = (self.mock_keychain && fake).then_some(FAKE_CAPTURE);
            for name in SWITCHES.into_iter().chain(mock).chain(capture) {
                line.append_switch(Some(&CefString::from(name)));
            }
            let held = switch(line, "disable-features");
            let disabled = match held.as_str() {
                "" => DISABLED_FEATURES.to_owned(),
                held => format!("{held},{DISABLED_FEATURES}"),
            };
            line.append_switch_with_value(
                Some(&CefString::from("disable-features")),
                Some(&CefString::from(disabled.as_str())),
            );
        }

        fn browser_process_handler(&self) -> Option<BrowserProcessHandler> {
            Some(Process::new())
        }
    }
}

wrap_browser_process_handler! {
    struct Process;

    impl BrowserProcessHandler {
        fn on_context_initialized(&self) {
            run::ready();
        }

        fn default_client(&self) -> Option<Client> {
            Some(window::client())
        }
    }
}
