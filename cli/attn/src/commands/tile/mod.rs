mod help_generated;
mod table_generated;

use super::{Run, Stop, print_stdout};
use crate::client::Reply;
use crate::command::{self, Command, Family, Parsed};
use attn_protocol::{
    TileCloseResult, TileListResult, TileListing, TileMethod, TileMoveResult, TilePressResult,
    TileShotResult, TileShowResult,
};
use std::fmt::Write as _;

struct Tile;

pub fn run(run: &mut Run<'_>, args: &[String]) -> Result<(), Stop> {
    command::run_group(run, &Tile, args)
}

impl Family for Tile {
    fn group(&self) -> &'static str {
        "tile"
    }

    fn flags(&self) -> &'static [&'static str] {
        table_generated::FLAGS
    }

    fn commands(&self) -> &'static [Command] {
        table_generated::COMMANDS
    }

    fn group_help(&self) -> &'static str {
        help_generated::GROUP_HELP
    }

    fn help(&self, verb: &str) -> &'static str {
        help_generated::help(verb)
    }

    fn usage(&self, verb: &str) -> &'static str {
        help_generated::usage(verb)
    }

    fn before_send(&self, cmd: &Command, parsed: &mut Parsed) -> Result<(), Stop> {
        if cmd.name == "move"
            && !parsed.has("desktop")
            && let Some(only) = parsed.args.remove("tile")
        {
            parsed.args.insert("desktop".to_string(), only);
        }
        Ok(())
    }

    fn present(
        &self,
        run: &mut Run<'_>,
        cmd: &Command,
        parsed: &Parsed,
        reply: &Reply,
    ) -> Result<(), Stop> {
        let result = command::result(reply);
        let out = match cmd.name {
            "ls" => {
                let listed: TileListResult = command::decode(run, self, cmd, &result)?;
                tiles(&listed.tiles)
            }
            "show" => {
                let shown: TileShowResult = command::decode(run, self, cmd, &result)?;
                let mut out = shown_tile(&shown);
                if parsed.args.contains_key("method") {
                    out.push_str(&in_full(&shown.methods));
                }
                out
            }
            "shot" => {
                let shot: TileShotResult = command::decode(run, self, cmd, &result)?;
                format!("{} ({}x{})\n", shot.file, shot.width, shot.height)
            }
            "press" => {
                let pressed: TilePressResult = command::decode(run, self, cmd, &result)?;
                match pressed.missed.as_deref() {
                    Some(missed) if !missed.is_empty() => {
                        format!("missed: {}\n", missed.join(", "))
                    }
                    _ => "ok\n".to_string(),
                }
            }
            "move" => {
                let moved: TileMoveResult = command::decode(run, self, cmd, &result)?;
                let (tile, desktop) = (&moved.tile, &moved.desktop);
                match moved.unchanged {
                    Some(true) => format!("{tile} is on {desktop} already\n"),
                    _ => format!("moved {tile} to {desktop} ({})\n", moved.desktop_id),
                }
            }
            "close" => {
                let closed: TileCloseResult = command::decode(run, self, cmd, &result)?;
                format!("closed {}\n", closed.tile)
            }
            _ => return command::print_result(run, self, cmd, &result),
        };
        print_stdout(&out);
        Ok(())
    }
}

fn tiles(listed: &[TileListing]) -> String {
    if listed.is_empty() {
        return "no tiles in this profile\n".to_string();
    }
    let mut out = String::new();
    for tile in listed {
        let active = if tile.active == Some(true) {
            "  active"
        } else {
            ""
        };
        let _ = writeln!(
            out,
            "{}  {}  {}  ({}){active}",
            tile.tile, tile.kind, tile.title, tile.desktop
        );
    }
    out
}

fn shown_tile(shown: &TileShowResult) -> String {
    let mut out = tiles(std::slice::from_ref(&shown.tile));
    if let Some(opens) = shown.opens.as_deref().filter(|opens| !opens.is_empty()) {
        let _ = writeln!(out, "opens: {}", opens.join(", "));
    }
    if shown.methods.is_empty() {
        out.push_str("no methods\n");
    }
    for method in &shown.methods {
        let line = format!(
            "  {}  {}  {}",
            method.name,
            method.effect.as_str(),
            method.summary.as_deref().unwrap_or("")
        );
        let _ = writeln!(out, "{}", line.trim_end());
    }
    for event in shown.events.iter().flatten() {
        let value = event.value.as_ref().map(ToString::to_string);
        let line = format!("  {}  event  {}", event.name, value.unwrap_or_default());
        let _ = writeln!(out, "{}", line.trim_end());
    }
    out
}

fn in_full(methods: &[TileMethod]) -> String {
    let mut out = String::new();
    for method in methods {
        if let Some(runs) = &method.command {
            let _ = writeln!(out, "runs: attn {runs}");
        }
        if let Some(args) = &method.args {
            let _ = writeln!(
                out,
                "args: {}",
                serde_json::to_string_pretty(args).unwrap_or_default()
            );
        }
        if let Some(result) = &method.result {
            let _ = writeln!(
                out,
                "result: {}",
                serde_json::to_string_pretty(result).unwrap_or_default()
            );
        }
    }
    out
}
