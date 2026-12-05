//! The Machines tile, the title bar's chip and the health tag Settings → Machines shows.

use attn_ui::Tokens;
use attn_ui::blocks::{Block, Card as CardBlock, Inline, Notice, Reader, Room, Standing};
use attn_ui::system::{
    DotShape, DotSize, Tone, Type, dot, dot_on_line, press_area, sparkline, tag, words,
};
use rune::{Color, El, Tx, col, row};

use super::{Card, Health, Machines, Vitals};
use crate::State;

/// The narrowest a card grows from, so three fit the prototype's narrow tile (C-narrow.png on
/// s-dpxppz, 640 points across) and a fourth goes onto the next line.
const CARD_FLOOR: f32 = 160.0;

pub(crate) fn ink(health: &Health, t: &Tokens) -> Color {
    match health {
        Health::Ok => t.success,
        Health::Busy | Health::Other(_) => t.accent,
        Health::Strained => t.warning,
        Health::Unreachable => t.error,
    }
}

fn tone(health: &Health) -> Tone {
    match health {
        Health::Ok => Tone::Good,
        Health::Busy | Health::Other(_) => Tone::Neutral,
        Health::Strained => Tone::Warn,
        Health::Unreachable => Tone::Bad,
    }
}

/// A machine's health as Settings → Machines tags its row.
pub(crate) fn health_tag(key: String, card: &Card, t: &Tokens) -> El {
    El::from(tag(
        key,
        card.health.word().to_owned(),
        tone(&card.health),
        t,
    ))
    .role("status")
}

/// The title bar's chip: the worst machine, its health, and how many others are not ok. Nothing
/// while every machine is ok.
pub(crate) fn chip(state: &State, t: &Tokens) -> Option<El> {
    if !super::enabled(&state.facts) {
        return None;
    }
    let (worst, others) = super::worst(&state.window.machines.cards)?;
    let health = worst.health.word();
    let said = match others {
        0 => format!("{} {health}", worst.name),
        n => format!("{} {health} +{n}", worst.name),
    };
    let face = Inline::joined()
        .child(dot_on_line(ink(&worst.health, t), Type::Small))
        .child(words(worst.name.clone(), Type::Name, t.text_primary))
        .child(words(health.to_owned(), Type::Small, ink(&worst.health, t)))
        .children((others > 0).then(|| words(format!("+{others}"), Type::Small, t.text_tertiary)));
    Some(
        press_area(
            "titlebar.machines",
            &format!("Machines: {said}"),
            false,
            false,
            face,
            t,
            |state: &mut State, tx: &mut Tx| super::open(state, tx),
        )
        .into(),
    )
}

/// What a Machines tile shows: a card for each machine when the home has more than one, then the
/// chosen machine's vitals line.
pub(crate) fn tile_body(machines: &Machines, facts: &attn_client::Facts, t: &Tokens) -> El {
    let mut page = Reader::new();
    if !super::enabled(facts) {
        page = page.push(
            Notice::info(
                "machines.off",
                "Machine health is off. Turn it on in Settings → Experimental.",
            )
            .build(t),
        );
    } else {
        if let Some(why) = &machines.refused {
            page = page.push(Notice::error("machines.refused", why.clone()).build(t));
        }
        let chosen = super::chosen(machines);
        if machines.cards.len() > 1 {
            let picked = chosen.map(|c| c.id.as_str());
            page = page.push(Block::custom(
                "machines.cards",
                Inline::loose().w_full().items_start().children(
                    machines
                        .cards
                        .iter()
                        .map(|card| card_el(card, picked == Some(card.id.as_str()), t)),
                ),
            ));
        }
        page = match chosen {
            Some(card) => page.push(Block::custom(
                "machines.vitals",
                vitals_line(card, machines.cards.len() == 1, t),
            )),
            None if machines.refused.is_none() => page.push(Block::custom(
                "machines.waiting",
                words("Asking the home…", Type::Small, t.text_tertiary),
            )),
            None => page,
        };
    }
    page.build("machines.tile", Room::Narrow, t)
}

fn card_el(card: &Card, picked: bool, t: &Tokens) -> El {
    let key = format!("machines.card.{}", card.id);
    let health = ink(&card.health, t);
    let head = row()
        .w_full()
        .items_center()
        .child(
            Inline::joined()
                .grow(1.0)
                .child(dot(health, DotShape::Filled, DotSize::Small))
                .child(
                    words(card.name.clone(), Type::Name, t.text_primary)
                        .shrink()
                        .min_w(0.0),
                ),
        )
        .child(
            words(card.health.word().to_owned(), Type::Small, health).key(format!("{key}.health")),
        );
    let mut lines: Vec<El> = Vec::new();
    match &card.vitals {
        Some(vitals) => {
            lines.push(spark(card, vitals, health));
            lines.push(
                words(
                    format!(
                        "{:.1}/{} cores · {} free · {}",
                        vitals.busy_cores,
                        vitals.cores,
                        bytes(vitals.memory_available),
                        agents(card)
                    ),
                    Type::Small,
                    t.text_secondary,
                )
                .wrap(),
            );
        }
        None => lines.push(words(agents(card), Type::Small, t.text_secondary)),
    }
    let mut why = Inline::tight();
    if let Some(reason) = &card.reason {
        why = why.child(
            words(reason.clone(), Type::Small, health)
                .key(format!("{key}.reason"))
                .wrap(),
        );
    }
    if card.health != Health::Unreachable {
        why = why.child(
            words(card.reach.clone(), Type::Small, t.text_tertiary).key(format!("{key}.reach")),
        );
    }
    lines.push(why);
    let label = format!("{}, {}", card.name, card.health.word());
    let id = card.id.clone();
    let block = CardBlock::new(key)
        .control("button", label)
        .standing(if picked {
            Standing::Picked
        } else {
            Standing::Resting
        })
        .push(head)
        .push_all(lines)
        .build(t)
        .on_press_tx(move |state: &mut State, _: &mut Tx| super::choose(state, &id));
    col().grow_from(1.0, CARD_FLOOR).min_w(0.0).child(block)
}

/// The chosen machine's vitals on one wrapping line: why it is not ok first, then each vital.
/// With one machine there are no cards, so the line leads with its name and health.
fn vitals_line(card: &Card, alone: bool, t: &Tokens) -> El {
    let health = ink(&card.health, t);
    let mut line = Inline::tight().w_full();
    let mut said: Vec<El> = Vec::new();
    if alone {
        line = line.child(words(card.name.clone(), Type::Name, t.text_primary));
        said.push(
            Inline::joined()
                .child(dot(health, DotShape::Filled, DotSize::Small))
                .child(words(card.health.word().to_owned(), Type::Small, health)),
        );
    }
    if let Some(reason) = &card.reason {
        said.push(words(reason.clone(), Type::Small, health).key("machines.vitals.reason"));
    }
    match &card.vitals {
        Some(vitals) => {
            said.push(
                Inline::tight()
                    .child(words(cores(vitals), Type::Small, t.text_secondary))
                    .child(spark(card, vitals, health)),
            );
            said.push(small(
                format!(
                    "{} available of {} GB",
                    bytes(vitals.memory_available),
                    whole_gigabytes(vitals.memory)
                ),
                t,
            ));
            if let Some((free, total)) = vitals.disk {
                said.push(small(
                    format!("{} free of {} GB", bytes(free), whole_gigabytes(total)),
                    t,
                ));
            }
            said.push(small(
                format!("{} live, {} working", card.live, card.working),
                t,
            ));
            said.push(small(card.reach.clone(), t));
            said.push(words(
                format!("{} · {}", vitals.os, vitals.arch),
                Type::Small,
                t.text_tertiary,
            ));
        }
        None => {
            said.push(small(
                format!("{} live, {} working", card.live, card.working),
                t,
            ));
            said.push(words(
                "no vitals until it answers",
                Type::Small,
                t.text_tertiary,
            ));
        }
    }
    let count = said.len();
    for (i, part) in said.into_iter().enumerate() {
        line = line.child(part);
        if i + 1 < count {
            line = line.child(words("·", Type::Small, t.text_tertiary));
        }
    }
    line
}

fn small(said: String, t: &Tokens) -> El {
    words(said, Type::Small, t.text_secondary)
}

fn spark(card: &Card, vitals: &Vitals, ink: Color) -> El {
    sparkline(card.samples.iter().copied(), vitals.cores as f32, ink)
}

fn cores(vitals: &Vitals) -> String {
    format!("{:.1} of {} cores", vitals.busy_cores, vitals.cores)
}

fn agents(card: &Card) -> String {
    match card.live {
        1 => "1 agent".to_owned(),
        n => format!("{n} agents"),
    }
}

#[allow(clippy::cast_precision_loss)]
fn bytes(value: i64) -> String {
    let gigabytes = value as f64 / 1e9;
    if gigabytes < 10.0 {
        format!("{gigabytes:.1} GB")
    } else {
        format!("{gigabytes:.0} GB")
    }
}

#[allow(clippy::cast_precision_loss)]
fn whole_gigabytes(value: i64) -> String {
    format!("{:.0}", value as f64 / 1e9)
}
