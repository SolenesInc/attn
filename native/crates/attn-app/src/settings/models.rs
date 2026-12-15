//! Settings → Models: the tier each adapter's models run at, as attn ships it or as the user
//! sets it, and the overrides for models no harness reports any more. A harness that runs in a
//! terminal and in a chat lists each adapter's models under its own heading.

use attn_protocol::{Harness, HarnessModel};
use attn_ui::Tokens;
use attn_ui::blocks::{Actions, Block, Facts, Inline, List, Notice, Prose, Section, Status};
use attn_ui::system::{ListRow, Reveal, Segment, Segmented, Size, Type, words};
use rune::{El, Key, KeyEvent, Tx};

use super::autosave::{self, Codec};
use super::catalogs::{self, TIER_OVERRIDES};
use super::harnesses;
use attn_ui::system::Button;

use super::route::{TierInfo, TierOverride, tier_label, tier_overrides};
use crate::State;
use crate::harness::catalog::{self, CHAT_KIND, TERMINAL_KIND};

const TIERS: [&str; 3] = ["light", "standard", "deep"];

fn stored(entries: &[TierOverride]) -> String {
    serde_json::to_string(entries).expect("tier overrides serialize")
}

const OVERRIDES_CODEC: Codec = Codec {
    actual: |settings, key| stored(&tier_overrides(settings.get(key).map(String::as_str))),
    serialize: |_, draft| Ok(stored(&tier_overrides(Some(draft)))),
};

/// The page's field, with how it reads and saves.
pub(super) fn fields() -> Vec<(String, Codec)> {
    vec![(TIER_OVERRIDES.into(), OVERRIDES_CODEC)]
}

/// One adapter of a harness, whose models the page lists under their own heading.
struct Adapter<'a> {
    harness: &'a Harness,
    kind: &'static str,
    discovery: bool,
}

impl Adapter<'_> {
    fn key(&self) -> String {
        match self.kind {
            CHAT_KIND => format!("settings.models.{}.chat", self.harness.id),
            _ => format!("settings.models.{}", self.harness.id),
        }
    }

    fn title(&self) -> String {
        match self.kind {
            CHAT_KIND => format!("{} in a chat", self.harness.name),
            _ => self.harness.name.clone(),
        }
    }

    fn available(&self) -> bool {
        catalog::adapter(self.harness, self.kind)
            .is_some_and(attn_protocol::HarnessAdapter::available)
    }

    fn owns(&self, entry: &TierOverride) -> bool {
        entry.harness == self.harness.id && entry.kind == self.kind
    }
}

/// The offered adapters of every listed harness, a harness's terminal before its chat.
fn adapters(listed: &[Harness]) -> Vec<Adapter<'_>> {
    (listed.iter())
        .flat_map(|harness| {
            [TERMINAL_KIND, CHAT_KIND]
                .into_iter()
                .filter_map(move |kind| {
                    let adapter = catalog::adapter(harness, kind).filter(|a| a.offered)?;
                    Some(Adapter {
                        harness,
                        kind,
                        discovery: adapter.options.discovery,
                    })
                })
        })
        .collect()
}

/// Discovers the catalog of every offered adapter of every listed harness, which the page
/// shows. Whether it asked.
pub(super) fn discover(state: &mut State, tx: &mut Tx) -> bool {
    let wanted: Vec<(String, &'static str)> = (adapters(&harnesses::listed(state)).into_iter())
        .filter(|a| a.discovery)
        .map(|a| (a.harness.id.clone(), a.kind))
        .collect();
    (wanted.into_iter()).fold(false, |asked, (id, kind)| {
        asked | catalogs::discover_at(state, "", true, &id, kind, false, tx)
    })
}

fn entries(state: &State) -> Vec<TierOverride> {
    tier_overrides(Some(state.window.settings.autosave.draft(TIER_OVERRIDES)))
}

fn same(entry: &TierOverride, kind: &str, model: &HarnessModel) -> bool {
    entry.harness == model.harness && entry.kind == kind && entry.model == model.id
}

/// Gives `model` of the `kind` adapter the tier `tier`, or attn's shipped tier when there is
/// none or it is the same.
fn set_tier(state: &mut State, kind: &str, model: &HarnessModel, tier: Option<&str>, tx: &mut Tx) {
    let mut next: Vec<TierOverride> = entries(state)
        .into_iter()
        .filter(|e| !same(e, kind, model))
        .collect();
    if let Some(tier) = tier
        && model.shipped_tier.as_deref() != Some(tier)
    {
        next.push(TierOverride {
            harness: model.harness.clone(),
            kind: kind.to_owned(),
            model: model.id.clone(),
            tier: tier.to_owned(),
        });
    }
    autosave::apply(state, TIER_OVERRIDES, &stored(&next), tx);
}

fn remove(state: &mut State, entry: &TierOverride, tx: &mut Tx) {
    let next: Vec<TierOverride> = entries(state).into_iter().filter(|e| e != entry).collect();
    autosave::apply(state, TIER_OVERRIDES, &stored(&next), tx);
}

fn joined(provider: &str, model: &str) -> String {
    if provider.is_empty() || model.starts_with(&format!("{provider}/")) {
        model.to_owned()
    } else {
        format!("{provider} / {model}")
    }
}

fn model_row(adapter: &Adapter, model: &HarnessModel, entries: &[TierOverride], t: &Tokens) -> El {
    let kind = adapter.kind;
    let own = entries.iter().find(|e| same(e, kind, model));
    let alias = model.tier_source == "alias";
    let selected = if alias {
        None
    } else {
        own.map(|e| e.tier.clone())
            .filter(|tier| !tier.is_empty())
            .or_else(|| model.shipped_tier.clone())
    };
    let shown = if model.name.is_empty() {
        &model.id
    } else {
        &model.name
    };
    let name = joined(&model.provider, shown);
    let key = format!("{}.model.{}", adapter.key(), model.id);
    let mark = TierInfo::mark(
        Some(&TierInfo {
            tier: selected.clone(),
            source: model.tier_source.clone(),
        }),
        true,
    );
    let mut detail = if alias {
        "The harness decides this alias’s model.".to_owned()
    } else {
        format!(
            "{}attn: {}",
            if own.is_some() { "Your tier · " } else { "" },
            model.shipped_tier.as_deref().unwrap_or("no tier")
        )
    };
    if model.name != model.id {
        detail.push_str(&format!(" · {}", model.id));
    }
    let tiers = (!alias).then(|| {
        let reset = model.clone();
        El::from(
            Segmented::new(format!("{key}.tiers"), format!("Tier for {name}"))
                .options(TIERS.into_iter().map(|tier| {
                    let model = model.clone();
                    Segment::new(format!("{key}.tier.{tier}"), tier_label(tier))
                        .chosen(selected.as_deref() == Some(tier))
                        .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                            set_tier(state, kind, &model, Some(tier), tx)
                        })
                }))
                .build(t),
        )
        .on_key(move |state: &mut State, ev: &KeyEvent, tx: &mut Tx| {
            if matches!(ev.key, Key::Delete | Key::Backspace) {
                set_tier(state, kind, &reset, None, tx);
                return true;
            }
            false
        })
    });
    let reset = own.is_some().then(|| {
        let model = model.clone();
        quiet(
            format!("{key}.reset"),
            &format!("Reset tier for {name}"),
            "Reset",
            t,
            move |state, tx| set_tier(state, kind, &model, None, tx),
        )
    });
    let line = Inline::tight()
        .children((!mark.is_empty()).then(|| {
            words(mark.clone(), Type::Small, t.warning)
                .key(format!("{key}.tier"))
                .label(mark)
        }))
        .child(
            words(detail.clone(), Type::Small, t.text_tertiary)
                .key(format!("{key}.detail"))
                .label(detail)
                .wrap(),
        );
    item(&key, &name, t)
        .subtitle_el(line)
        .controls(tiers.into_iter().chain(reset), Reveal::Always)
        .build(t)
}

/// A model's line in its harness's list: no card, a
/// hairline under it.
/// A still, wrapping row of a models list, its name keyed `{key}.name`.
fn item(key: &str, name: &str, t: &Tokens) -> ListRow {
    ListRow::new(key.to_owned(), name.to_owned())
        .still()
        .wrap()
        .title_el(
            words(name.to_owned(), Type::Body, t.text_primary)
                .key(format!("{key}.name"))
                .label(name.to_owned())
                .wrap_anywhere()
                .w_full()
                .min_w(0.0),
        )
}

fn orphan_row(adapter: &Adapter, entry: &TierOverride, t: &Tokens) -> El {
    let name = &entry.model;
    let key = format!("{}.orphan.{name}", adapter.key());
    let removed = entry.clone();
    let detail = format!("Your tier: {}", entry.tier);
    item(&key, name, t)
        .subtitle_el(
            Inline::tight().child(
                words(detail.clone(), Type::Small, t.text_tertiary)
                    .key(format!("{key}.detail"))
                    .label(detail)
                    .wrap(),
            ),
        )
        .controls(
            [quiet(
                format!("{key}.remove"),
                "Remove",
                "Remove",
                t,
                move |state, tx| remove(state, &removed, tx),
            )],
            Reveal::Always,
        )
        .build(t)
}

fn default_name(
    adapter: &Adapter,
    found: &catalogs::Discovered,
    models: &[HarnessModel],
    tier: &str,
) -> String {
    if found.loading {
        return "Updating…".into();
    }
    let id = found.catalog.and_then(|c| c.tier_default(tier));
    models
        .iter()
        .find(|m| {
            Some(m.id.as_str()) == id
                && m.tier.as_deref() == Some(tier)
                && m.access != "unsupported"
        })
        .map(|m| {
            if m.name.is_empty() {
                m.id.clone()
            } else {
                m.name.clone()
            }
        })
        .unwrap_or_else(|| format!("none found, {} decides", adapter.harness.name))
}

fn adapter_block(state: &State, adapter: &Adapter, entries: &[TierOverride], t: &Tokens) -> Block {
    let discovery = adapter.discovery;
    let found = catalogs::at(
        state,
        "",
        true,
        &adapter.harness.id,
        adapter.kind,
        discovery,
    );
    let models: &[HarnessModel] = found.catalog.map_or(&[], |c| c.models.as_slice());
    let key = adapter.key();
    let title = adapter.title();
    let mut section = Section::new(key.clone(), title.clone())
        .region(format!("{title} models"))
        .push(
            Facts::new(format!("{key}.defaults"))
                .fact(
                    format!("{key}.light-default"),
                    "Light default",
                    default_name(adapter, &found, models, "light"),
                )
                .fact(
                    format!("{key}.deep-default"),
                    "Deep default",
                    default_name(adapter, &found, models, "deep"),
                )
                .build(t),
        );
    if discovery {
        let (id, kind) = (adapter.harness.id.clone(), adapter.kind);
        section = section.push(
            Actions::new(format!("{key}.actions"))
                .push(quiet(
                    format!("{key}.refresh"),
                    "Refresh",
                    "Refresh",
                    t,
                    move |state, tx| {
                        catalogs::discover_at(state, "", true, &id, kind, true, tx);
                    },
                ))
                .build(),
        );
    }
    if let Some(error) = found.error {
        section = section.push(Notice::warn(format!("{key}.error"), error.to_owned()).build(t));
    }
    if !discovery {
        section = section.push(
            Prose::hint(
                format!("{key}.no-catalog"),
                "This harness does not report a model catalog.",
            )
            .build(t),
        );
    }
    if found.loading && found.catalog.is_none() {
        section = section
            .push(Status::new(format!("{key}.discovering"), "Discovering models…", true).build(t));
    }
    if !models.is_empty() {
        section = section.push(
            List::new(format!("{key}.models"), format!("{title} models"))
                .rows(models.iter().map(|m| model_row(adapter, m, entries, t)))
                .build(t),
        );
    }
    let shows_orphans =
        !discovery || found.catalog.is_some() || found.error.is_some() || !adapter.available();
    let orphans: Vec<&TierOverride> = entries
        .iter()
        .filter(|e| adapter.owns(e) && shows_orphans && !models.iter().any(|m| m.id == e.model))
        .collect();
    if !orphans.is_empty() {
        let title = if found.error.is_some() || !adapter.available() {
            "Saved overrides"
        } else {
            "No longer reported"
        };
        section = section.push(
            Section::new(format!("{key}.orphans"), title)
                .push(
                    List::new(format!("{key}.orphans.list"), title)
                        .rows(orphans.into_iter().map(|e| orphan_row(adapter, e, t)))
                        .build(t),
                )
                .build(t),
        );
    }
    section.build(t)
}

fn missing_harnesses(listed: &[Harness], entries: &[TierOverride], t: &Tokens) -> Option<Block> {
    let missing: Vec<&TierOverride> = entries
        .iter()
        .filter(|e| !listed.iter().any(|h| h.id == e.harness))
        .collect();
    if missing.is_empty() {
        return None;
    }
    let rows: Vec<El> = missing
        .into_iter()
        .map(|entry| {
            let harness = match entry.kind.as_str() {
                CHAT_KIND => format!("{} in a chat", entry.harness),
                _ => entry.harness.clone(),
            };
            let said = format!("{harness} / {} · {}", entry.model, entry.tier);
            let key = match entry.kind.as_str() {
                CHAT_KIND => format!(
                    "settings.models.missing.{}.chat/{}",
                    entry.harness, entry.model
                ),
                _ => format!("settings.models.missing.{}/{}", entry.harness, entry.model),
            };
            let removed = entry.clone();
            item(&key, &said, t)
                .controls(
                    [quiet(
                        format!("{key}.remove"),
                        "Remove",
                        "Remove",
                        t,
                        move |state, tx| remove(state, &removed, tx),
                    )],
                    Reveal::Always,
                )
                .build(t)
        })
        .collect();
    Some(
        Section::new(
            "settings.block.models-missing",
            "Harnesses no longer reported",
        )
        .push(
            List::new("settings.models.missing", "Harnesses no longer reported")
                .rows(rows)
                .build(t),
        )
        .build(t),
    )
}

pub(super) fn page(state: &State, t: &Tokens) -> Vec<Block> {
    let listed = harnesses::listed(state);
    let entries = entries(state);
    let mut out = Vec::new();
    if !state.facts.harnesses_loaded {
        out.push(Status::new("settings.models.loading", "Loading harnesses…", true).build(t));
    }
    out.extend(
        (adapters(&listed).iter())
            .map(|a| adapter_block(state, a, &entries, t))
            .chain(missing_harnesses(&listed, &entries, t)),
    );
    out
}

/// A quiet model action, which outside Delegation draws as any other action.
fn quiet(
    key: String,
    label: &str,
    shown: &'static str,
    t: &Tokens,
    press: impl Fn(&mut State, &mut Tx) + 'static,
) -> El {
    Button::new(shown)
        .size(Size::Compact)
        .on_press_tx(press)
        .build(t)
        .key(key)
        .label(label)
        .into()
}
