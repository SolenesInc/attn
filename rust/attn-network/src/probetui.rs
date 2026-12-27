//! A terminal program that draws what Codex and Claude draw, for checks of terminals.

mod claude;
mod codex;

use std::io::Result;
use std::time::Duration;

use attn_rt::CancelCtx;
use attn_rt::golang::quote;
use tokio::io::{AsyncWrite, AsyncWriteExt};
use tokio::sync::mpsc;
use tokio::time::{Instant, MissedTickBehavior, interval_at};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Style {
    Codex,
    Claude,
}

impl Style {
    pub fn as_str(self) -> &'static str {
        match self {
            Style::Codex => "codex",
            Style::Claude => "claude",
        }
    }

    pub fn parse(text: &str) -> std::result::Result<Style, String> {
        match text {
            "codex" => Ok(Style::Codex),
            "claude" => Ok(Style::Claude),
            _ => Err(format!(
                "probetui: unknown style {} (want \"codex\" or \"claude\")",
                quote(text)
            )),
        }
    }

    pub fn startup(self, rows: i32) -> String {
        match self {
            Style::Codex => codex::startup(rows),
            Style::Claude => claude::startup(),
        }
    }

    pub fn frame(self, cols: i32, rows: i32, seq: i32) -> String {
        match self {
            Style::Codex => codex::frame(cols, rows, seq),
            Style::Claude => claude::frame(cols, rows, seq),
        }
    }

    pub fn on_resize(self) -> String {
        match self {
            Style::Codex => codex::on_resize(),
            Style::Claude => claude::on_resize(),
        }
    }

    pub fn teardown(self) -> String {
        match self {
            Style::Codex => codex::teardown(),
            Style::Claude => claude::teardown(),
        }
    }
}

async fn put(to: &mut (impl AsyncWrite + Unpin), text: &str) -> Result<()> {
    to.write_all(text.as_bytes()).await?;
    to.flush().await
}

/// Draws until the context ends. `winch` tells of each change of the size, which `size` then answers as columns and rows.
pub async fn run(
    ctx: &CancelCtx,
    to: &mut (impl AsyncWrite + Unpin),
    style: Style,
    size: impl Fn() -> Result<(i32, i32)>,
    mut winch: mpsc::Receiver<()>,
    interval: Duration,
) -> Result<()> {
    let (mut cols, mut rows) = size().map_err(|err| {
        let why = attn_rt::golang::text::os_error(&err);
        std::io::Error::new(err.kind(), format!("probetui: initial size: {why}"))
    })?;
    put(to, &style.startup(rows)).await?;
    let mut seq = 1;
    put(to, &style.frame(cols, rows, seq)).await?;
    #[expect(
        clippy::disallowed_methods,
        reason = "the probe is a process of its own, without the daemon's clock"
    )]
    let mut ticker = interval_at(Instant::now() + interval, interval);
    ticker.set_missed_tick_behavior(MissedTickBehavior::Skip);
    loop {
        tokio::select! {
            _ = ctx.done() => return put(to, &style.teardown()).await,
            Some(()) = winch.recv() => {
                match size() {
                    Ok(now) if now != (cols, rows) => (cols, rows) = now,
                    _ => continue,
                }
                put(to, &style.on_resize()).await?;
            }
            _ = ticker.tick() => {}
        }
        seq += 1;
        put(to, &style.frame(cols, rows, seq)).await?;
    }
}

fn csi(params: &str, last: char) -> String {
    format!("\x1b[{params}{last}")
}

fn private_mode(set: bool, modes: &[&str]) -> String {
    csi(
        &format!("?{}", modes.join(";")),
        if set { 'h' } else { 'l' },
    )
}

fn cup(row: i32, col: i32) -> String {
    csi(&format!("{row};{col}"), 'H')
}

const ERASE_LINE: &str = "\x1b[K";
const ERASE_SCREEN: &str = "\x1b[2J";
const DEVICE_QUERY: &str = "\x1b[c";
const CURSOR_QUERY: &str = "\x1b[6n";

fn sgr(params: &str) -> String {
    csi(params, 'm')
}

fn osc(code: &str, data: &str) -> String {
    format!("\x1b]{code};{data}\x1b\\")
}

fn hyperlink(url: &str, text: &str) -> String {
    format!("{}{text}{}", osc("8", &format!(";{url}")), osc("8", ";"))
}

fn banner_geometry_row(cols: i32, rows: i32) -> String {
    format!("ATTN-PROBE {cols}x{rows}")
}

fn banner_style_row(style: Style, seq: i32) -> String {
    format!("style={} seq={seq} READY", style.as_str())
}

fn fill_row(cols: i32, rows: i32, seq: i32, row: i32) -> String {
    let fill = if (row + seq + rows) % 2 == 1 {
        "."
    } else {
        "#"
    };
    fill.repeat(usize::try_from(cols).unwrap_or(0))
}

/// Only ever asked about ASCII.
fn truncate_to_width(text: &str, cols: i32) -> &str {
    let cols = usize::try_from(cols).unwrap_or(0);
    &text[..cols.min(text.len())]
}
