mod dormant_allocator;

use std::process::ExitCode;

use attn_app::automation::{AppHooks, enabled, manifest_path};
use attn_app::instance::remove_app_pid;
use attn_app::window_host::{Shown, WindowHost};
use attn_automation::Server;
use attn_client::{Performance, Pulse, Store};
use dormant_allocator::DormantAllocator;
use rune::{FrameEncoded, FrameOutcome};
use std::sync::Arc;

#[global_allocator]
static ALLOCATOR: DormantAllocator = DormantAllocator::new();

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--automation-headless") {
        return match attn_app::headless::run(&args) {
            Ok(()) => ExitCode::SUCCESS,
            Err(reason) => {
                eprintln!("attn-app: {reason}");
                ExitCode::FAILURE
            }
        };
    }
    rune_mac::launch();
    let launch = match attn_app::launch::prepare() {
        Ok(Some(launch)) => launch,
        Ok(None) => return ExitCode::SUCCESS,
        Err(reason) => {
            eprintln!("attn-app: {reason}");
            return ExitCode::FAILURE;
        }
    };
    let store = Store::default();
    let frames = Pulse::default();
    let shown = Shown::default();
    let performance = Performance::default();
    let frame_cost = attn_app::FrameCost::default();
    let automation = enabled(&launch.instance.name);
    if let Some(debug) = automation
        .then(|| attn_app::instance::debug_dir(&launch.instance.bundle_id))
        .flatten()
    {
        ALLOCATOR.start();
        attn_app::frame_recorder::start(&debug);
    }
    let prefs = rune::prefs::Prefs::open(&launch.instance.bundle_id);
    let app = attn_app::native_app(&launch.instance.bundle_id, prefs)
        .on_frame_encoded({
            let (frames, performance, frame_cost, shown) = (
                frames.clone(),
                performance.clone(),
                frame_cost.clone(),
                shown.clone(),
            );
            move |frame| {
                measure(&performance, frame);
                if frame.outcome() == FrameOutcome::Unchanged {
                    shown.unchanged();
                }
                frame_cost.record(frame.update_ms().unwrap_or(0.0));
                attn_app::frame_recorder::record(frame);
                frames.beat();
            }
        })
        .on_frame_drawn({
            let (frames, shown) = (frames.clone(), shown.clone());
            move |rt| {
                shown.drew(rt.stats.commits);
                frames.beat();
            }
        });
    let handle = app.handle();
    #[cfg(target_os = "macos")]
    let app = app.on_ready({
        let pages = handle.clone();
        let cookie_jar = attn_app::instance::browser_cookie_jar(&launch.instance.bundle_id);
        let daemon = format!("127.0.0.1:{}", launch.instance.ws_port);
        let frameworks = std::env::current_exe()
            .ok()
            .and_then(|exe| attn_app::browser::engine::frameworks(&exe));
        let profiles = attn_app::instance::chromium_profiles(&launch.instance.bundle_id);
        let chrome = launch.instance.chrome(automation);
        let keychain_service = launch.instance.chromium_keychain_service();
        move |window| {
            let pages = pages.clone();
            let chromium =
                profiles
                    .clone()
                    .zip(frameworks.clone())
                    .map(|(profiles, frameworks)| attn_app::browser::cef::Dirs {
                        frameworks,
                        profiles,
                        chrome: chrome.clone(),
                        keychain_service: keychain_service.clone(),
                    });
            attn_app::browser::mac::install(
                window,
                move || pages.wake(),
                automation,
                cookie_jar.clone(),
                daemon.clone(),
                chromium,
            );
        }
    });
    let _automation = automation
        .then(|| {
            let host = Arc::new(WindowHost {
                handle: handle.clone(),
                frames: frames.clone(),
                shown,
            });
            let manifest = manifest_path(&launch.instance.bundle_id).ok_or("no home directory")?;
            Server::start(host, Arc::new(AppHooks), &manifest)
        })
        .transpose()
        .unwrap_or_else(|reason| {
            eprintln!("attn-app: automation is off: {reason}");
            None
        });
    attn_app::crash_log::watch(attn_app::crash_log::STILL_RUNNING_AFTER, {
        let handle = handle.clone();
        move |outlived| {
            handle.update_if(move |_, _| {
                if !stopped_by_a_panic() {
                    outlived();
                }
                false
            });
        }
    });
    let waker = handle.clone();
    let main = handle.clone();
    let data_dir = launch.instance.data_dir.clone();
    let logo_cache_dir = launch.instance.data_dir.join("cache").join("harness-logos");
    let (_links, _window) = attn_app::connect(
        &store,
        attn_app::LastProfile::in_dir(&launch.instance.data_dir),
        |terminals, replies| launch.link_config(terminals, replies, performance),
        frames,
        move || waker.wake(),
        move |update| handle.update_if(update),
    );
    #[cfg(target_os = "macos")]
    let links = &_links;
    #[cfg(target_os = "macos")]
    let _network = {
        let home = links.home.commands();
        attn_app::network::watch(move || home.network_changed())
    };
    let opener = Arc::new(attn_app::window_host::NativeOpener);
    #[cfg(target_os = "macos")]
    let capture = (
        store.clone(),
        links.home.commands(),
        launch.instance.data_dir.clone(),
        automation
            .then(|| attn_app::automation::capture_manifest_path(&launch.instance.bundle_id))
            .flatten(),
    );
    let menus = main.clone();
    let bundle_id = launch.instance.bundle_id.clone();
    #[cfg(target_os = "macos")]
    let capture_owner = main.clone();
    main.update(Box::new(
        move |state: &mut attn_app::State, _: &mut rune::Tx| {
            state.cache_logos_in(logo_cache_dir);
            state.copy_drafts_in(&data_dir);
            state.measure_frames(frame_cost);
            if let Some(debug) = attn_app::instance::debug_dir(&bundle_id) {
                state.log_input_to(&debug);
            }
            state.open_tile_windows(opener);
            #[cfg(target_os = "macos")]
            {
                let (store, daemon, data_dir, manifest) = capture;
                let window = attn_app::quick_capture::mac::open(
                    &store,
                    daemon,
                    data_dir.clone(),
                    manifest,
                    move || {
                        capture_owner.update(Box::new(
                            |state: &mut attn_app::State, _: &mut rune::Tx| {
                                state.quick_capture_runs();
                            },
                        ));
                    },
                );
                state.use_quick_capture(window, &data_dir);
            }
            if cfg!(target_os = "macos") {
                state.follow_menus(Arc::new(move |keymap| {
                    if let Err(why) = menus.set_menu(attn_app::menu_items(keymap)) {
                        eprintln!("attn-app: the menu bar keeps its keys: {why}");
                    }
                }));
            }
        },
    ));
    app.run();
    attn_app::frame_recorder::stop();
    remove_app_pid();
    ExitCode::SUCCESS
}

#[cfg(target_os = "macos")]
use attn_app::browser::cef::stopped_by_a_panic;

#[cfg(not(target_os = "macos"))]
fn stopped_by_a_panic() -> bool {
    false
}

fn measure(performance: &Performance, frame: &FrameEncoded) {
    match frame.outcome() {
        FrameOutcome::Drawn => {
            performance.drawn(frame.update_ms().unwrap_or(0.0) + frame.encode_ms().unwrap_or(0.0))
        }
        FrameOutcome::Unchanged => performance.unchanged(),
        _ => performance.skipped(),
    }
}
