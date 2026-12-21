//! A chat's cards drawn two ways while the chat scrolls, as P9 of the bots plan lets the host
//! choose: one script for each card, a VM a card given its subject, dropped when the card leaves
//! view; or one script that draws every card in view, here given the cards in view as a stored list
//! the host changes as cards come and go.

use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;

use attn_tile::Data;
use attn_tile::store::Change;

use super::world::{SCREEN, Window};
use super::{frame, quantile};

const VIEW: (f32, f32) = (900.0, 600.0);
/// A message row and a card row as a chat draws them, in points.
const ENTRY_H: f32 = 60.0;
const CARD_H: f32 = 96.0;
const STEP: f32 = 20.0;

const CARD: &str = r#"
local ui = require("@rune/ui")
local attn = require("@attn/attn")
local function card(s)
	return ui.col({ key = `card.{s.seed}` }, {
		ui.row({}, { ui.text("Pinned"), ui.text(s.seed) }),
		ui.text(s.title),
		ui.row({ key = `card.{s.seed}.open`, role = "button", label = "Open", onPress = function()
			attn.run("agent.open", { id = s.seed })
		end }, { ui.text("Open") }),
	})
end
return {
	render = function()
		return card(attn.subject())
	end,
}
"#;

const EVERY_CARD: &str = r#"
local ui = require("@rune/ui")
local attn = require("@attn/attn")
local store = require("@attn/store")
local shown = store.list("chat", "cards", { order = function(item, read, key) return { key } end })
local function card(s)
	return ui.col({ key = `card.{s.seed}` }, {
		ui.row({}, { ui.text("Pinned"), ui.text(s.seed) }),
		ui.text(s.title),
		ui.row({ key = `card.{s.seed}.open`, role = "button", label = "Open", onPress = function()
			attn.run("agent.open", { id = s.seed })
		end }, { ui.text("Open") }),
	})
end
return {
	render = function()
		local cards = {}
		for i, s in shown:items() do
			cards[i] = card(s)
		end
		return ui.col({}, cards)
	end,
}
"#;

fn card_path(card: usize) -> Vec<String> {
    vec!["chat".to_owned(), "cards".to_owned(), format!("{card:06}")]
}

#[derive(Clone, Copy, PartialEq)]
enum Form {
    EachCard,
    EveryCard,
}

fn subject(card: usize) -> Data {
    Data::Map(BTreeMap::from([
        (
            "seed".to_owned(),
            Data::from(format!("s-{card:06}").as_str()),
        ),
        (
            "title".to_owned(),
            Data::from(format!("Clean up the flaky tests, part {card}").as_str()),
        ),
    ]))
}

/// The cards whose rows meet the view when its top is at `top`, in a chat of `entries` where
/// every tenth entry is a card.
fn in_view(entries: usize, top: f32) -> Vec<usize> {
    let block = 9.0 * ENTRY_H + CARD_H;
    (0..entries / 10)
        .filter(|card| {
            let at = *card as f32 * block + 9.0 * ENTRY_H;
            at + CARD_H > top && at < top + VIEW.1
        })
        .collect()
}

fn show(
    window: &mut Window,
    form: Form,
    files: &Arc<BTreeMap<String, String>>,
    was: &[usize],
    cards: &[usize],
) {
    window.update(|world| match form {
        Form::EachCard => {
            let keep: HashSet<String> = cards.iter().map(|c| format!("card-{c}")).collect();
            world.scripts.forget(&keep);
            world.screens = (keep.iter())
                .map(|k| (k.clone(), "notes".to_owned(), files.clone()))
                .collect();
            world.subjects = cards
                .iter()
                .map(|c| (format!("card-{c}"), subject(*c)))
                .collect();
            world.shown = keep;
        }
        Form::EveryCard => {
            let gone =
                (was.iter().filter(|c| !cards.contains(c))).map(|c| Change::remove(card_path(*c)));
            let came = (cards.iter().filter(|c| !was.contains(c)))
                .map(|c| Change::put(card_path(*c), subject(*c)));
            world.scripts.apply(gone.chain(came).collect());
            world.screens = vec![("cards".to_owned(), "notes".to_owned(), files.clone())];
            world.shown = HashSet::from(["cards".to_owned()]);
        }
    });
}

struct Run {
    open_ms: f64,
    updates: Vec<f64>,
    module_ms: Vec<f64>,
    arrivals: Vec<f64>,
    starts: Vec<f64>,
    memory: usize,
    live_most: usize,
    idle_wake: bool,
}

fn module_ms(window: &Window) -> BTreeMap<String, (f64, f64)> {
    (window.world().shown.iter())
        .filter_map(|k| {
            window
                .world()
                .scripts
                .stats(k)
                .map(|s| (k.clone(), (s.script_ms, s.start_ms)))
        })
        .collect()
}

fn run(entries: usize, form: Form) -> Run {
    let script = match form {
        Form::EachCard => CARD,
        Form::EveryCard => EVERY_CARD,
    };
    let files = Arc::new(BTreeMap::from([(SCREEN.to_owned(), script.to_owned())]));
    let mut window = Window::sized(Vec::new(), VIEW);
    let height = (entries / 10) as f32 * (9.0 * ENTRY_H + CARD_H);
    let bottom = (height - VIEW.1).max(0.0);
    let mut cards = in_view(entries, bottom);
    window.update(|world| {
        world.cell = match form {
            Form::EachCard => (VIEW.0, CARD_H),
            Form::EveryCard => VIEW,
        }
    });
    show(&mut window, form, &files, &[], &cards);
    let open_ms = frame(&mut window) + frame(&mut window);
    let mut out = Run {
        open_ms,
        updates: Vec::new(),
        module_ms: Vec::new(),
        arrivals: Vec::new(),
        starts: Vec::new(),
        memory: 0,
        live_most: 0,
        idle_wake: false,
    };
    let mut top = bottom;
    while top > 0.0 {
        top = (top - STEP).max(0.0);
        let now = in_view(entries, top);
        let arrived = now.iter().any(|c| !cards.contains(c));
        if now != cards {
            show(&mut window, form, &files, &cards, &now);
            cards = now;
        }
        let before = module_ms(&window);
        let update = frame(&mut window);
        let after = module_ms(&window);
        let spent: f64 = (after.iter())
            .map(|(k, (ms, start))| match before.get(k) {
                Some((was, _)) => ms - was,
                None => {
                    out.starts.push(*start);
                    ms + start
                }
            })
            .sum();
        out.updates.push(update);
        out.module_ms.push(spent);
        if arrived {
            out.arrivals.push(update);
        }
        out.live_most = out.live_most.max(after.len());
        for key in after.keys() {
            out.memory = out.memory.max(window.stats(key).memory);
        }
    }
    window.frames(3);
    out.idle_wake = window.rt.wake_deadline().is_some();
    out
}

pub(crate) fn cards() {
    println!(
        "\n## A chat's cards while the chat scrolls from its end to its start ({} x {}, {STEP} points a frame, every tenth entry a card)\n",
        VIEW.0, VIEW.1
    );
    println!(
        "| Form | Entries | Open, ms | Update p50 / p99 / worst, ms | Module code a frame p50 / p99 / worst, ms | A card scrolling in: update p50 / worst, ms | Script start p50 / worst, ms | Most memory of one script, KB | Most scripts live | Frame asked while idle |"
    );
    println!("|---|---|---|---|---|---|---|---|---|---|");
    for entries in [200, 1_000] {
        for form in [Form::EachCard, Form::EveryCard] {
            let r = run(entries, form);
            let worst = |v: &[f64]| v.iter().copied().fold(0.0, f64::max);
            println!(
                "| {} | {entries} | {:.2} | {:.2} / {:.2} / {:.2} | {:.3} / {:.3} / {:.3} | {:.2} / {:.2} | {} | {} | {} | {} |",
                match form {
                    Form::EachCard => "one script for each card",
                    Form::EveryCard => "one script for every card",
                },
                r.open_ms,
                quantile(&r.updates, 0.5),
                quantile(&r.updates, 0.99),
                worst(&r.updates),
                quantile(&r.module_ms, 0.5),
                quantile(&r.module_ms, 0.99),
                worst(&r.module_ms),
                quantile(&r.arrivals, 0.5),
                worst(&r.arrivals),
                match r.starts.is_empty() {
                    true => "one start, at open".to_owned(),
                    false => format!("{:.2} / {:.2}", quantile(&r.starts, 0.5), worst(&r.starts)),
                },
                r.memory / 1024,
                r.live_most,
                if r.idle_wake { "yes" } else { "no" },
            );
        }
    }
}
