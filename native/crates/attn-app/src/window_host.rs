use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::time::Duration;

use attn_automation::{Bounds, Host, Inspection, WindowBounds, WindowInfo};
use attn_client::{Clock, Pulse};
use rune::{AppHandle, Runtime};

use crate::State;
use crate::desktop::layout::Frame;

pub struct WindowHost {
    pub handle: AppHandle<State>,
    pub frames: Pulse,
    pub shown: Shown,
}

/// How far the window has shown what its runtime built.
#[derive(Clone, Default)]
pub struct Shown(Arc<ShownFrames>);

#[derive(Default)]
struct ShownFrames {
    commits: AtomicU64,
    unchanged: AtomicU64,
}

impl Shown {
    /// The window drew what its runtime had built by `commits`.
    pub fn drew(&self, commits: u64) {
        self.0.commits.store(commits, Ordering::Release);
    }

    /// The window had a frame that changed nothing on screen.
    pub fn unchanged(&self) {
        self.0.unchanged.fetch_add(1, Ordering::AcqRel);
    }

    fn unchanged_frames(&self) -> u64 {
        self.0.unchanged.load(Ordering::Acquire)
    }
}

impl WindowHost {
    fn read<T: Send + 'static>(
        &self,
        f: impl FnOnce(&Runtime<State>) -> T + Send + 'static,
    ) -> Option<T> {
        let (reply, answer) = mpsc::channel();
        self.handle.inspect(move |rt| {
            let _ = reply.send(f(rt));
        });
        answer.recv().ok()
    }

    fn draws(&self, commits: u64, unchanged: u64, wait: Duration) -> Result<(), String> {
        let clock = Clock::system();
        loop {
            let seen = self.frames.count();
            let drew = self.shown.0.commits.load(Ordering::Acquire) >= commits;
            if drew || self.shown.unchanged_frames() > unchanged {
                return Ok(());
            }
            let left = wait.saturating_sub(clock.now());
            if left.is_zero() || !self.frames.wait_past(seen, left) {
                return Err(format!(
                    "waited {} ms (timeout_ms) for the window to draw its latest view; a covered or minimised window draws nothing until it shows",
                    wait.as_millis()
                ));
            }
        }
    }
}

impl Host<State> for WindowHost {
    fn inspect(&self, f: Inspection<State>) {
        self.handle.inspect(f);
    }

    fn frames(&self) -> &Pulse {
        &self.frames
    }

    fn window(&self) -> Option<WindowInfo> {
        self.read(|_| crate::frame::main_window()).flatten()
    }

    fn tile_windows(&self) -> Vec<(String, u64)> {
        self.read(|_| crate::frame::tile_windows())
            .unwrap_or_default()
    }

    fn drawn(&self, wait: Duration) -> Result<(), String> {
        let shown = self.shown.clone();
        let (commits, unchanged) = self
            .read(move |rt| (rt.stats.commits, shown.unchanged_frames()))
            .ok_or("the app closed before it answered")?;
        self.handle.wake();
        self.draws(commits, unchanged, wait)
    }

    fn shot(&self, path: &str, wait: Duration) -> Result<(), String> {
        let window = self
            .read(|_| crate::frame::main_window())
            .ok_or("shot: the app closed before it answered")?
            .ok_or("shot: the app has no window open to capture")?;
        self.drawn(wait).map_err(|why| format!("shot: {why}"))?;
        if let Some(dir) = std::path::Path::new(path).parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
        }
        let mut capture = capture(window.id, path);
        let program = capture.get_program().to_string_lossy().into_owned();
        let output = capture
            .output()
            .map_err(|e| format!("shot: run {program}: {e}"))?;
        if !output.status.success() {
            return Err(format!(
                "shot: {program} failed for window {}: {}{}",
                window.id,
                String::from_utf8_lossy(&output.stderr).trim(),
                CAPTURE_PERMISSION
            ));
        }
        Ok(())
    }

    fn window_bounds(&self) -> Option<WindowBounds> {
        self.read(|_| crate::frame::main_bounds()).flatten()
    }

    fn set_window_bounds(&self, asked: Bounds, wait: Duration) -> Result<WindowBounds, String> {
        const CLOSED: &str = "set_window_bounds: the app closed before it answered";
        self.read(move |_| crate::frame::move_main(asked))
            .ok_or(CLOSED)?
            .map_err(|e| format!("set_window_bounds: {e}"))?;
        let clock = Clock::system();
        loop {
            let seen = self.frames.count();
            let (got, laid_out) = self
                .read(|rt| (crate::frame::main_bounds(), rt.window_viewport()))
                .ok_or(CLOSED)?;
            let got = got.ok_or("set_window_bounds: the app has no window open")?;
            let at = got.logical_bounds;
            let reached = [
                (at.width, asked.width),
                (at.height, asked.height),
                (f64::from(laid_out.0), at.width),
                (f64::from(laid_out.1), at.height),
            ]
            .iter()
            .all(|(a, b)| (a - b).abs() <= 1.0);
            if reached {
                return Ok(got);
            }
            let left = wait.saturating_sub(clock.now());
            if left.is_zero() || !self.frames.wait_past(seen, left) {
                return Err(format!(
                    "set_window_bounds: asked for {asked:?}; after {} ms (timeout_ms) the window is at {at:?} and its view lays out at {} x {} points; the window's minimum size or the screen may hold its size back",
                    wait.as_millis(),
                    laid_out.0,
                    laid_out.1
                ));
            }
        }
    }
}

#[cfg(target_os = "macos")]
const CAPTURE_PERMISSION: &str = "; macOS refuses window captures to an app without Screen Recording permission (System Settings, Privacy & Security): grant it to this app, or capture from a process that has it with `screencapture -l<id>` and the id `native_windows` reports";
#[cfg(not(target_os = "macos"))]
const CAPTURE_PERMISSION: &str = "";

#[cfg(target_os = "macos")]
fn capture(window: u64, path: &str) -> Command {
    let mut command = Command::new("/usr/sbin/screencapture");
    command.args(["-x", "-o", &format!("-l{window}"), path]);
    command
}

#[cfg(not(target_os = "macos"))]
fn capture(window: u64, path: &str) -> Command {
    let mut command = Command::new("import");
    command.args(["-window", &window.to_string(), path]);
    command
}

pub struct NativeOpener;

struct NativeWindow {
    window: rune::WindowHandle,
    handle: AppHandle<State>,
}

impl crate::desktop::Opener for NativeOpener {
    fn open(
        &self,
        key: &str,
        frame: &Frame,
        setup: crate::desktop::Setup,
    ) -> Box<dyn crate::desktop::Opened> {
        let app = crate::tile_window_app((frame.width as f32, frame.height as f32));
        let handle = app.handle();
        let created = *frame;
        #[cfg(target_os = "macos")]
        let shows_pages = key.to_owned();
        let mut options = rune::WindowOptions::default();
        options.visible = false;
        options.always_on_top = crate::frame::harness_keeps_on_top();
        options.min_size = Some((320.0, 200.0));
        let first = handle.clone();
        let spec = rune::WindowSpec::from_app(key, app)
            .options(options)
            .on_created(move |window| {
                #[cfg(target_os = "macos")]
                crate::browser::mac::adopt_tile_window(&shows_pages, &window);
                if move_to(&window, &created) {
                    show_with_keys(&window, &first);
                }
            });
        let window = rune::open_window(spec);
        crate::frame::tile_window_opened(&window);
        let placed = window.clone();
        let terminals = {
            let handle = handle.clone();
            setup.terminals.for_window(move || handle.wake())
        };
        let deliver: crate::DeliverIf = {
            let handle = handle.clone();
            Arc::new(move |update| handle.update_if(update))
        };
        handle.update(setup.into_update(
            Box::new(move || content_frame(&placed)),
            terminals,
            deliver,
        ));
        Box::new(NativeWindow { window, handle })
    }
}

impl crate::desktop::Opened for NativeWindow {
    fn place(&self, frame: &Frame) {
        if move_to(&self.window, frame) {
            self.window.show();
        }
    }

    fn pop_out(&self, frame: &Frame) {
        if move_to(&self.window, frame) {
            show_with_keys(&self.window, &self.handle);
        }
    }

    fn focus(&self) {
        self.window.focus();
    }

    fn hide(&self) {
        self.window.hide();
    }

    fn update(&self, update: crate::UpdateIf) {
        self.handle.update_if(update);
    }
}

/// Shows `window` in front of the app's others and with the app's keys, without activating the
/// app. Elsewhere than macOS the window manager decides.
fn show_with_keys(window: &rune::WindowHandle, app: &AppHandle<State>) {
    window.show();
    #[cfg(target_os = "macos")]
    {
        let window = window.clone();
        app.update_if(move |_, _| {
            crate::browser::mac::take_keys(&window);
            false
        });
    }
    #[cfg(not(target_os = "macos"))]
    let _ = app;
}

fn move_to(window: &rune::WindowHandle, frame: &Frame) -> bool {
    let Some(p) = window.placement() else {
        return false;
    };
    let (dx, dy) = (
        p.content_position.0 - p.position.0,
        p.content_position.1 - p.position.1,
    );
    window.set_position((
        (frame.x * p.scale) as i32 - dx,
        (frame.y * p.scale) as i32 - dy,
    ));
    window.resize_instant((frame.width as f32, frame.height as f32));
    true
}

fn content_frame(window: &rune::WindowHandle) -> Option<Frame> {
    let p = window.placement()?;
    Some(Frame {
        x: f64::from(p.content_position.0) / p.scale,
        y: f64::from(p.content_position.1) / p.scale,
        width: f64::from(p.content_size.0) / p.scale,
        height: f64::from(p.content_size.1) / p.scale,
    })
}
