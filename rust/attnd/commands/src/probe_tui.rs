use std::mem;
use std::time::Duration;

use attn::go::flag::{Flag, FlagDefault, FlagSet};
use attn_network::probetui;
use attn_network::probetui::Style;
use attn_rt::CancelCtx;
use attn_rt::golang::text::os_error;
use tokio::signal::unix::{SignalKind, signal};
use tokio::sync::mpsc;

use crate::analytics::{OnFlagError, exit, parse_flags};
use attnd_base::commands::block_on;
use attnd_base::errprintln;

const DEFAULT_INTERVAL: Duration = Duration::from_millis(500);

/// Draws what an agent's program draws, until it is asked to stop.
pub fn run(args: &[String]) {
    let flag = |name, default, usage| Flag {
        name,
        default,
        usage,
    };
    let interval = FlagDefault::Duration(DEFAULT_INTERVAL.as_nanos() as i64);
    let mut flags = FlagSet::new(
        "_probe-tui",
        &[
            flag(
                "style",
                FlagDefault::String(""),
                "agent vocabulary to mirror: codex or claude",
            ),
            flag("interval", interval, "frame repaint interval"),
        ],
    );
    let _ = parse_flags(&mut flags, args, OnFlagError::Exit);
    let style = Style::parse(flags.string("style")).unwrap_or_else(|err| {
        errprintln!("attn _probe-tui: {err}");
        exit(2);
    });
    let Ok(interval) = u64::try_from(flags.duration("interval")) else {
        panic!("non-positive interval for NewTicker");
    };
    if let Err(err) = block_on(draw(style, Duration::from_nanos(interval))) {
        errprintln!("attn _probe-tui: {}", os_error(&err));
        exit(1);
    }
}

async fn draw(style: Style, interval: Duration) -> std::io::Result<()> {
    let (resized, winch) = mpsc::channel(1);
    let mut resizes = signal(SignalKind::window_change())?;
    let mut terminated = signal(SignalKind::terminate())?;
    let mut interrupted = signal(SignalKind::interrupt())?;
    let (ctx, stop) = CancelCtx::background().with_cancel();
    let signals = async {
        loop {
            tokio::select! {
                _ = resizes.recv() => drop(resized.try_send(())),
                _ = terminated.recv() => stop.cancel(),
                _ = interrupted.recv() => stop.cancel(),
            }
        }
    };
    let mut stdout = tokio::io::stdout();
    tokio::select! {
        drawn = probetui::run(&ctx, &mut stdout, style, size, winch, interval) => drawn,
        () = signals => Ok(()),
    }
}

fn size() -> std::io::Result<(i32, i32)> {
    let mut size: libc::winsize = unsafe { mem::zeroed() };
    if unsafe { libc::ioctl(libc::STDOUT_FILENO, libc::TIOCGWINSZ, &raw mut size) } != 0 {
        let err = std::io::Error::last_os_error();
        let why = format!("get terminal size: {}", os_error(&err));
        return Err(std::io::Error::new(err.kind(), why));
    }
    Ok((size.ws_col.into(), size.ws_row.into()))
}
