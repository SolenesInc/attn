use std::collections::{BTreeSet, HashMap};

use attn_ui::Tokens;
use attn_ui::blocks::{
    Actions, Block, Choices, Disclosure, Field, List, Notice, Prose, SettingGroup, SettingItem,
    Status,
};
use attn_ui::system::{
    Button, Check, Choice, FieldState, ListRow, Look, TextInput, Tone, line_box, tag,
};
use rune::{El, TextEdit, Tx};

use super::browser::profile_name;
use crate::State;
use crate::browser::chrome::{self, ChromeProfile, Copied, Site};

const KEY: &str = "settings.chromium.import";
const FILTER: &str = "settings.chromium.import.filter";
const SITES_AT_MOST: f32 = 240.0;

/// The imports from Chrome a person started, by the attn profile they import into.
#[derive(Default)]
pub(crate) struct Imports(HashMap<String, Import>);

#[derive(Default)]
struct Import {
    open: bool,
    profiles: Vec<ChromeProfile>,
    from: Option<ChromeProfile>,
    sites: Option<Vec<Site>>,
    picked: BTreeSet<String>,
    filter: TextEdit,
    trackers_shown: bool,
    importing: bool,
    result: Option<Imported>,
    unseen: bool,
    refused: Option<String>,
}

/// How the sites of an import fared, those that did not come over whole first.
struct Imported {
    sites: Vec<Copied>,
    details: bool,
}

impl Imported {
    fn new(mut sites: Vec<Copied>) -> Imported {
        sites.sort_by_key(|site| (site.copied > 0, whole(site)));
        Imported {
            sites,
            details: false,
        }
    }

    fn summary(&self, into: &str) -> String {
        let came = self.sites.iter().filter(|site| site.copied > 0).count();
        let left = self.sites.len() - came;
        if came == 0 {
            let left = count_of(left, "site", "sites");
            return format!(
                "Nothing was imported into {into}. No cookie of {left} could be copied."
            );
        }
        let partly = (self.sites.iter())
            .filter(|site| site.copied > 0 && !whole(site))
            .count();
        let mut said = format!("Imported {} into {into}.", count_of(came, "site", "sites"));
        if left > 0 {
            said.push_str(&format!(" {left} could not be imported."));
        }
        if partly > 0 {
            said.push_str(&format!(" {partly} may ask you to sign in again."));
        }
        said
    }
}

fn whole(site: &Copied) -> bool {
    site.partitioned + site.unreadable + site.refused == 0
}

impl Import {
    fn wanted(&self) -> String {
        self.filter.text.trim().to_lowercase()
    }

    fn matching(&self, tracker: bool) -> impl Iterator<Item = &Site> {
        let wanted = self.wanted();
        (self.sites.iter().flatten())
            .filter(move |site| site.tracker == tracker && site.domain.contains(&wanted))
    }

    /// The sites the list shows: those that match the filter, trackers last and only once the
    /// person asked for them.
    fn shown(&self) -> impl Iterator<Item = &Site> {
        let trackers = self.matching(true).filter(|_| self.trackers_shown);
        self.matching(false).chain(trackers)
    }

    fn trackers_hidden(&self) -> usize {
        if self.trackers_shown {
            return 0;
        }
        self.matching(true).count()
    }
}

fn import(state: &mut State) -> &mut Import {
    let profile = state.facts.profiles.selected.clone();
    of(state, &profile)
}

fn of<'a>(state: &'a mut State, profile: &str) -> &'a mut Import {
    let all = &mut state.window.settings.imports.0;
    all.entry(profile.to_owned()).or_default()
}

fn open(state: &mut State, _: &mut Tx) {
    let (profiles, refused) = match chrome::profiles() {
        Ok(profiles) => (profiles, None),
        Err(why) => (Vec::new(), Some(why)),
    };
    let only = (profiles.len() == 1).then(|| profiles[0].clone());
    *import(state) = Import {
        open: refused.is_none(),
        profiles,
        refused,
        ..Import::default()
    };
    if let Some(only) = only {
        read(state, only);
    }
}

fn close(state: &mut State, _: &mut Tx) {
    *import(state) = Import::default();
}

/// Settings opens: what an import said the last time it was open is gone, and a picker or an
/// import under way stays.
pub(super) fn forget_told(state: &mut State) {
    let all = &mut state.window.settings.imports.0;
    all.retain(|_, import| import.open || std::mem::take(&mut import.unseen));
}

fn toggle_details(state: &mut State, _: &mut Tx) {
    if let Some(result) = &mut import(state).result {
        result.details = !result.details;
    }
}

fn read(state: &mut State, from: ChromeProfile) {
    let profile = state.facts.profiles.selected.clone();
    let asked = chrome::read_sites(&profile, &from, state.wall_ms());
    let import = import(state);
    import.from = Some(from);
    import.sites = None;
    import.picked.clear();
    import.filter = TextEdit::default();
    import.trackers_shown = false;
    import.refused = asked.err();
}

/// The sites of Chrome's profile `from` were read for `profile`.
pub(crate) fn sites_read(
    state: &mut State,
    profile: &str,
    from: &str,
    result: Result<Vec<Site>, String>,
) {
    let import = of(state, profile);
    if import.from.as_ref().map(|shown| shown.folder.as_str()) != Some(from) {
        return;
    }
    match result {
        Ok(sites) => import.sites = Some(sites),
        Err(why) => import.refused = Some(why),
    }
}

fn select_shown(state: &mut State, _: &mut Tx) {
    let import = import(state);
    let shown: Vec<String> = import.shown().map(|site| site.domain.clone()).collect();
    import.picked.extend(shown);
}

fn clear(state: &mut State, _: &mut Tx) {
    import(state).picked.clear();
}

fn show_trackers(state: &mut State, _: &mut Tx) {
    import(state).trackers_shown = true;
}

fn start(state: &mut State, tx: &mut Tx) {
    let profile = state.facts.profiles.selected.clone();
    let now_ms = state.wall_ms();
    let import = import(state);
    let Some(from) = import.from.clone() else {
        return;
    };
    import.refused = None;
    import.importing = true;
    let sites = import.picked.iter().cloned().collect();
    if let Err(why) = chrome::import(&profile, &from.folder, sites, now_ms) {
        imported(state, &profile, Err(why));
        return;
    }
    tx.scroll_into_view_in(super::BODY, format!("{KEY}.importing"));
}

/// An import into `profile` ended.
pub(crate) fn imported(state: &mut State, profile: &str, result: Result<Vec<Copied>, String>) {
    let unseen = !super::is_open(state);
    let import = of(state, profile);
    import.importing = false;
    match result {
        Ok(imported) => {
            *import = Import {
                result: Some(Imported::new(imported)),
                unseen,
                ..Import::default()
            };
        }
        Err(why) => import.refused = Some(why),
    }
}

pub(super) fn group(state: &State, t: &Tokens) -> Option<Block> {
    if !chrome::offered() {
        return None;
    }
    let into = profile_name(state);
    let none = Import::default();
    let imports = &state.window.settings.imports.0;
    let import = (imports.get(&state.facts.profiles.selected)).unwrap_or(&none);
    let mut about = format!(
        "Copy the logins of sites you pick from Google Chrome into {into}'s browser tiles, once."
    );
    if !import.open {
        about.push_str(" Agents that use this browser can act as you on those sites.");
    }
    let refused = (import.refused.as_ref())
        .map(|why| Notice::error(format!("{KEY}.error"), why.clone()).build(t));
    let row = SettingItem::item(format!("{KEY}.row"), "Copy your logins").subtitle_keyed(
        format!("{KEY}.about"),
        about,
        t,
    );
    let row = if import.importing {
        row.under_blocks(refused)
            .under_blocks([importing(import, t)])
    } else if import.open {
        row.under_blocks(refused).under_panel(picker(import, t))
    } else {
        let choose = Button::new("Import from Chrome")
            .on_press(open)
            .build(t)
            .key(format!("{KEY}.open"));
        let fared = import
            .result
            .iter()
            .flat_map(|result| fared(result, into, t));
        row.actions([choose.into()])
            .under_blocks(refused.into_iter().chain(fared))
    };
    Some(
        SettingGroup::new(KEY, "Logins from Chrome")
            .aside(format!("in {into}"))
            .row(row)
            .build(t),
    )
}

fn importing(import: &Import, t: &Tokens) -> Block {
    let sites = count_of(import.picked.len(), "site", "sites");
    Status::new(
        format!("{KEY}.importing"),
        format!(
            "Importing {sites}… macOS may ask up to twice to use “Chrome Safe Storage”. Choose \
             Allow, not Always Allow, so it asks again next time."
        ),
        true,
    )
    .build(t)
}

fn picker(import: &Import, t: &Tokens) -> Vec<Block> {
    let mut blocks = Vec::new();
    let count = import.profiles.len();
    if count > 1 {
        blocks.push(
            Choices::new(format!("{KEY}.profiles"), "Chrome profile")
                .options(import.profiles.iter().enumerate().map(|(i, profile)| {
                    let choose = profile.clone();
                    Choice::new(
                        format!("{KEY}.profile.{}", profile.folder),
                        profile.name.clone(),
                    )
                    .chosen(import.from.as_ref() == Some(profile))
                    .build(
                        (i, count),
                        t,
                        move |state: &mut State, _: &mut Tx| {
                            read(state, choose.clone());
                        },
                    )
                }))
                .build(),
        );
    }
    match &import.sites {
        Some(_) => blocks.extend(sites_field(import, t)),
        None if import.from.is_some() && import.refused.is_none() => blocks
            .push(Status::new(format!("{KEY}.reading"), "Reading Chrome's sites…", true).build(t)),
        None => {}
    }
    let picked = import.picked.len();
    blocks.push(
        Actions::new(format!("{KEY}.actions"))
            .push(
                Button::new(match picked {
                    0 => "Import".to_owned(),
                    picked => format!("Import {}", count_of(picked, "site", "sites")),
                })
                .look(Look::Primary)
                .disabled(picked == 0)
                .on_press(start)
                .build(t)
                .key(format!("{KEY}.start")),
            )
            .push(
                Button::new("Cancel")
                    .on_press(close)
                    .build(t)
                    .key(format!("{KEY}.cancel")),
            )
            .build(),
    );
    blocks
}

fn sites_field(import: &Import, t: &Tokens) -> Vec<Block> {
    let hidden = import.trackers_hidden();
    let list = List::new(format!("{KEY}.sites"), "Sites with cookies in Chrome").rows(
        import.shown().map(|site| {
            let domain = site.domain.clone();
            Check::new(format!("{KEY}.site.{domain}"), domain.clone())
                .note(count_of(site.cookies, "cookie", "cookies"))
                .checked(import.picked.contains(&domain))
                .build(t, move |state: &mut State, _: &mut Tx| {
                    let picked = &mut self::import(state).picked;
                    if !picked.remove(&domain) {
                        picked.insert(domain.clone());
                    }
                })
                .into()
        }),
    );
    let none = if hidden > 0 {
        "Only trackers match."
    } else {
        "No such site."
    };
    let list = list.empty(format!("{KEY}.sites.empty"), none, None);
    vec![
        Field::new(FILTER, "Sites to import")
            .control(line_box(
                TextInput::new(&import.filter)
                    .key(FILTER)
                    .label("Find a site")
                    .placeholder("Find a site")
                    .on_edit(|state: &mut State| &mut self::import(state).filter),
                FieldState::Ready,
                t,
            ))
            .build(t),
        select_actions(import, hidden, t),
        Notice::warn(
            format!("{KEY}.warning"),
            "Agents can act as you on every site you import.",
        )
        .build(t),
        Field::new(
            format!("{KEY}.picked"),
            format!("{} picked", import.picked.len()),
        )
        .control(list.scrolling_up_to(SITES_AT_MOST, t))
        .build(t),
    ]
}

fn select_actions(import: &Import, hidden: usize, t: &Tokens) -> Block {
    let shown = import.shown().count();
    let all_picked = import
        .shown()
        .all(|site| import.picked.contains(&site.domain));
    let select = if import.wanted().is_empty() {
        "Select all".to_owned()
    } else {
        format!("Select {shown} shown")
    };
    let mut actions = Actions::new(format!("{KEY}.select"))
        .push(
            Button::new(select)
                .disabled(all_picked)
                .on_press(select_shown)
                .build(t)
                .key(format!("{KEY}.select.shown")),
        )
        .push(
            Button::new("Clear")
                .disabled(import.picked.is_empty())
                .on_press(clear)
                .build(t)
                .key(format!("{KEY}.select.clear")),
        );
    if hidden > 0 {
        actions = actions.then_end().push(
            Button::new(format!("Show {}", count_of(hidden, "tracker", "trackers")))
                .on_press(show_trackers)
                .build(t)
                .key(format!("{KEY}.trackers")),
        );
    }
    actions.build()
}

fn fared(result: &Imported, into: &str, t: &Tokens) -> Vec<Block> {
    let said = result.summary(into);
    let key = format!("{KEY}.result");
    let dismiss = Button::new("Dismiss")
        .on_press(close)
        .build(t)
        .key(format!("{key}.dismiss"));
    let said = if result.sites.iter().any(|site| site.copied > 0) {
        Notice::info(key, said)
    } else {
        Notice::error(key, said)
    };
    let label = if result.details {
        "Hide details"
    } else {
        "Show details"
    };
    let mut details = Disclosure::new(
        format!("{KEY}.details"),
        label,
        result.details,
        toggle_details,
    );
    if result.details {
        let rows = result.sites.iter().map(|site| fared_row(site, t));
        let list = List::new(format!("{KEY}.imported"), "Imported sites").rows(rows);
        details = details
            .push(
                Prose::hint(
                    format!("{KEY}.reload"),
                    "Reload a page that was already open to see it signed in. Some sites, Google \
                     among them, can tie a login to Chrome and ask you to sign in again.",
                )
                .build(t),
            )
            .push(Block::custom(
                format!("{KEY}.imported.block"),
                list.scrolling_up_to(SITES_AT_MOST, t),
            ));
    }
    vec![said.action(dismiss).build(t), details.build(t)]
}

fn fared_row(site: &Copied, t: &Tokens) -> El {
    let missed = [
        (site.partitioned, "tied to another site"),
        (site.unreadable, "unreadable"),
        (site.refused, "refused by Chromium"),
    ];
    let missed: Vec<String> = (missed.into_iter())
        .filter(|(count, _)| *count > 0)
        .map(|(count, why)| format!("{count} {why}"))
        .collect();
    let key = format!("{KEY}.imported.{}", site.site);
    let copied = format!("{} copied", count_of(site.copied, "cookie", "cookies"));
    let said = if missed.is_empty() {
        copied
    } else {
        format!("{copied}, not copied: {}", missed.join(", "))
    };
    let failed = (!missed.is_empty())
        .then(|| El::from(tag(format!("{key}.missed"), "Incomplete", Tone::Warn, t)));
    ListRow::new(key, site.site.clone())
        .still()
        .wrap()
        .title(site.site.clone())
        .subtitle(said, t)
        .controls(failed, attn_ui::system::Reveal::Always)
        .build(t)
}

fn count_of(count: usize, one: &str, many: &str) -> String {
    format!("{count} {}", if count == 1 { one } else { many })
}
