use std::collections::{BTreeMap, HashSet};
use std::fmt::Write;

use attn_garden::layouttree::{self, *};
use attn_garden::profilemigration::{self, GroupState, Manifest, Plan};
use attn_garden::profiles::{self, Desktop, Error, Pane, Profile};
use attn_protocol::ProfileID;
use attn_rt::golang::quote;
use serde::Deserialize;

use super::*;

fn outlined(node: &Node) -> String {
    let mut traits = String::new();
    if node.column_traits() != ColumnTraits::default() {
        traits = shown_traits(node.column_traits());
    }
    if let Some(window) = &node.window {
        write!(traits, "@{}", window.x).unwrap();
    }
    match &node.kind[..] {
        "" => "-".into(),
        "pane" => format!("{}{traits}", node.pane_id),
        "tile" => format!(
            "{}:{}:{}:{}:{}:{}/{}{traits}",
            node.tile_id,
            node.tile_kind,
            node.tile_params,
            node.tile_session_id,
            node.show_requests,
            node.tab_shown,
            node.tabs.len()
        ),
        kind => {
            let children: Vec<String> = node.children.iter().map(outlined).collect();
            let locked = if node.ratio_locked { "!" } else { "" };
            format!(
                "{kind}{traits}{locked}[{} {} {:.6}{}]({})",
                node.split_id,
                node.direction,
                node.ratio,
                node.ratio_mode,
                children.join(" ")
            )
        }
    }
}

fn shown_traits(traits: ColumnTraits) -> String {
    format!(
        "{{{} {} {}}}",
        traits.wanted_cols, traits.wanted_area_cols, traits.accordion
    )
}

struct Layouts<S> {
    tree: Node,
    other: Node,
    splits: S,
}

impl<S: FnMut() -> String> Layouts<S> {
    /// What the step tells beside whether it was done, or None when it was refused.
    fn take(&mut self, step: &[String]) -> Option<String> {
        let (tree, other) = (&self.tree, &self.other);
        let step: Vec<&str> = step.iter().map(String::as_str).collect();
        let before = |at: usize| step[at] == "before";
        let ratio = |at: usize| step[at].parse::<f64>().unwrap();
        let row = || RowMove {
            leaf_id: step[1].into(),
            anchor_id: step[2].into(),
            whole_column: step[3] == "whole",
            direction: step[4].into(),
            before: before(5),
            ratio: ratio(6),
        };
        let tile = |id: &str, kind: &str, params: &str, session: &str| TileLeaf {
            tile_id: id.into(),
            tile_kind: kind.into(),
            tile_params: params.into(),
            tile_session_id: attn_protocol::SessionID::new(session),
        };
        let next = match step[0] {
            "split" => {
                layouttree::split(tree, step[1], step[2], &(self.splits)(), step[3], ratio(4))
            }
            "dock" => {
                let at = Placement::new(step[2], before(3), &(self.splits)(), ratio(5));
                dock_tile(tree, step[1], &at, &tile(step[4], "browser", "p", "s-1"))
            }
            "dock_column" => dock_tile_beside_column(
                tree,
                step[1],
                before(2),
                &tile(step[3], "markdown", "/a", ""),
                &mut self.splits,
            ),
            "column" => place_column(
                tree,
                step[1],
                before(2),
                default_layout(step[3]),
                &mut self.splits,
            ),
            "remove" => remove(tree, step[1]),
            "ratio" => set_split_ratio(tree, step[1], ratio(2)),
            "row" => move_within_row(tree, &row(), &mut self.splits),
            "stack" => move_in_stack(tree, step[1], step[2] == "down"),
            "traits" => {
                let traits = ColumnTraits {
                    wanted_cols: step[2].parse().unwrap(),
                    wanted_area_cols: step[3].parse().unwrap(),
                    accordion: step[2] == "0",
                };
                set_column_traits(tree, step[1], traits)
            }
            "pop" => {
                let frame = TileWindow {
                    x: ratio(2),
                    width: 3.0,
                    ..TileWindow::default()
                };
                pop_out(tree, step[1], frame)
            }
            "back" => bring_back(tree, step[1]),
            "show" => request_tile_show(tree, step[1]),
            "session" => update_tile_session_id(tree, step[1], step[2]),
            "params" => update_tile_params(tree, step[1], step[2]),
            "replace" => replace_tile(tree, step[1], tile(step[2], "seed", "r", "")),
            "tabs" => {
                let tabs = (0..step[2].parse().unwrap()).map(|at: usize| Tab {
                    id: format!("tab{at}"),
                    url: "u<&>".into(),
                    pinned: at == 1,
                    ..Tab::default()
                });
                let tabs: Vec<Tab> = tabs.collect();
                update_tile_tabs(tree, step[1], &tabs, step[3].parse().unwrap())
            }
            "rebalance" => Some(rebalance(tree.clone())),
            "swap" => {
                std::mem::swap(&mut self.tree, &mut self.other);
                return Some(String::new());
            }
            "leave" => {
                let at = Placement::new(step[3], before(4), &(self.splits)(), ratio(5));
                let moved = move_leaf_between_layouts(tree, other, step[1], step[2], &at, step[6])?;
                (self.tree, self.other) = (moved.source_layout, moved.target_layout);
                return Some(format!(
                    " {} {}",
                    moved.final_leaf_id,
                    outlined(&moved.leaf)
                ));
            }
            "leave_row" => {
                let moved = move_between_rows(tree, other, &row(), step[7], &mut self.splits)?;
                (self.tree, self.other) = (moved.source_layout, moved.target_layout);
                let moved = moved.moved.iter();
                return Some(format!(
                    " {}",
                    list(moved.map(|leaf| format!("{{{} {}}}", leaf.from, leaf.to)))
                ));
            }
            step => panic!("{step}"),
        };
        self.tree = next?;
        Some(String::new())
    }
}

fn looked(tree: &Node, names: &[String]) -> String {
    let mut out = String::new();
    writeln!(
        out,
        "leaves {} {} {} {} {}",
        list(leaf_ids(tree)),
        list(pane_ids(tree)),
        list(tile_ids(tree)),
        list(main_leaf_ids(tree)),
        layout_empty(tree)
    )
    .unwrap();
    for column in columns(tree) {
        writeln!(out, "column {}", list(leaf_ids(column))).unwrap();
    }
    for (at, id) in names.iter().enumerate() {
        let others = names.iter().enumerate();
        let surviving = others.filter(|(i, _)| *i != at && (i + at) % 3 != 0);
        let surviving: HashSet<String> = surviving.map(|(_, name)| name.clone()).collect();
        let column = column_of(tree, id);
        let fraction = tile_fraction_by_id(tree, id);
        writeln!(
            out,
            "{id} {} {} {} {} {} {} {:.6} {} {} {} {} {}",
            has_pane(tree, id),
            has_tile(tree, id),
            has_leaf(tree, id),
            popped(tree, id),
            column.unwrap_or_default(),
            column.is_some(),
            fraction.unwrap_or_default(),
            fraction.is_some(),
            same_column(tree, id, &names[0]),
            shown_traits(column_traits_of(tree, id)),
            quote(&left_neighbour(tree, id, &surviving).unwrap_or_default()),
            quote(&next_in_position(tree, id, &surviving, &names[at / 2..]).unwrap_or_default()),
        )
        .unwrap();
    }
    writeln!(out, "{}", told(validate(tree).map(|()| "valid"))).unwrap();
    out
}

#[test]
fn layouts_change_as_gos_do() {
    let mut go = Go::read("layouttree.");
    let names = ["a", "b", "c", "d", "e", "f", "t1", "t2", "t3"].map(String::from);
    go.agrees("layouttree.steps", |question| {
        let mut layouts = Layouts {
            tree: Node::default(),
            other: Node::default(),
            splits: counting("s"),
        };
        let mut out = String::new();
        for step in read::<Vec<Vec<String>>>(question) {
            let told = layouts.take(&step);
            let done = told.is_some();
            let told = told.unwrap_or_default();
            writeln!(out, "{} {done}{told} {}", step[0], outlined(&layouts.tree)).unwrap();
        }
        let stored = told(encode_layout(&layouts.tree));
        format!(
            "{out}{}{stored}\n{}",
            looked(&layouts.tree, &names),
            outlined(&layouts.other)
        )
    });
    go.agrees("layouttree.odd", |question| {
        let Ok(tree) = decode_layout(question) else {
            return "error".into();
        };
        format!(
            "{}\n{}\n{}\n{} {}",
            told(validate(&tree).map(|()| "valid")),
            outlined(&tree),
            outlined(&rebalance(tree.clone())),
            list(leaf_ids(&tree)),
            layout_empty(&tree)
        )
    });
    go.agrees("layouttree.real", |question| {
        let tree = decode_layout(question).unwrap();
        let names = leaf_ids(&tree);
        let again = encode_layout(&rebalance(tree.clone())).unwrap();
        let mut out = format!("true\n{again}\n{}\n", looked(&tree, &names));
        for name in &names {
            let next = remove(&tree, name);
            let done = next.is_some();
            writeln!(out, "{done} {}", outlined(&next.unwrap_or_default())).unwrap();
        }
        out
    });
    go.agrees("layouttree.markdown_tile_id", |question| {
        let (machine, path) = two(question);
        markdown_tile_id(machine, path)
    });
    go.all_asked();
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase", default)]
#[derive(Default)]
struct AskedPane {
    #[serde(rename = "PaneID")]
    pane_id: String,
    #[serde(rename = "DesktopID")]
    desktop_id: String,
    kind: String,
    #[serde(rename = "SessionID")]
    session_id: String,
    #[serde(rename = "RuntimeID")]
    runtime_id: String,
    title: String,
    status: String,
    error: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct AskedDesktop {
    #[serde(rename = "ID")]
    id: String,
    #[serde(rename = "ProfileID")]
    profile_id: String,
    name: String,
    kind: String,
    shortcut_slot: i64,
    ephemeral: bool,
    order_key: String,
    tree: Node,
    narrowest_cols: i64,
    #[serde(rename = "ActivePaneID")]
    active_pane_id: String,
    focus_history: Option<Vec<String>>,
    panes: Option<Vec<AskedPane>>,
    revision: i64,
}

impl From<AskedDesktop> for Desktop {
    fn from(asked: AskedDesktop) -> Desktop {
        let panes = asked.panes.unwrap_or_default().into_iter();
        Desktop {
            id: asked.id,
            profile_id: ProfileID::new(asked.profile_id),
            name: asked.name,
            kind: asked.kind,
            shortcut_slot: asked.shortcut_slot,
            ephemeral: asked.ephemeral,
            order_key: asked.order_key,
            tree: asked.tree,
            narrowest_cols: asked.narrowest_cols,
            active_pane_id: asked.active_pane_id,
            focus_history: asked.focus_history.unwrap_or_default(),
            panes: panes
                .map(|pane| Pane {
                    pane_id: pane.pane_id,
                    desktop_id: pane.desktop_id,
                    kind: pane.kind,
                    session_id: attn_protocol::SessionID::new(pane.session_id),
                    runtime_id: pane.runtime_id,
                    title: pane.title,
                    status: pane.status,
                    error: pane.error,
                })
                .collect(),
            revision: asked.revision,
        }
    }
}

fn desktops(asked: Option<Vec<AskedDesktop>>) -> Vec<Desktop> {
    let asked = asked.unwrap_or_default().into_iter();
    asked.map(Desktop::from).collect()
}

fn refused(err: &Error) -> String {
    format!("{} {} {err}", err.code.as_str(), err.is_not_found())
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct DesktopAsked {
    desktop: AskedDesktop,
    previous: Node,
    focus: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct AskedProfile {
    #[serde(rename = "ID")]
    id: String,
    name: String,
    #[serde(rename = "CurrentDesktopID")]
    current_desktop_id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct RosterAsked {
    profile: AskedProfile,
    desktops: Option<Vec<AskedDesktop>>,
    refs: Vec<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct AskedTile {
    #[serde(rename = "TileID")]
    id: String,
    #[serde(rename = "TileKind")]
    kind: String,
    #[serde(rename = "TileParams")]
    params: String,
}

fn checked(desktop: &Desktop) -> String {
    let checked = profiles::check_desktop(desktop);
    checked.map_or_else(|err| refused(&err), |()| "fine".into())
}

#[test]
fn profiles_settle_and_name_desktops_as_gos_do() {
    let mut go = Go::read("profiles.");
    go.agrees("profiles.desktop", |question| {
        let asked: DesktopAsked = read(question);
        let desktop = Desktop::from(asked.desktop);
        let settled = [
            desktop.clone(),
            profiles::settle(desktop.clone()),
            profiles::settle_after(desktop.clone(), &asked.previous, profiles::recent_then_left),
            profiles::settle_after(
                desktop.clone(),
                &asked.previous,
                profiles::recent_then_position,
            ),
            profiles::focus(desktop.clone(), &asked.focus),
            profiles::focus(desktop, ""),
        ];
        let settled = settled.iter().map(|desktop| {
            format!(
                "{} {} {} {}\n",
                quote(&desktop.active_pane_id),
                quoted(&desktop.focus_history),
                outlined(&desktop.tree),
                checked(desktop)
            )
        });
        settled.collect()
    });
    go.agrees("profiles.name", |name| {
        let valid = profiles::validate_name("desktop", name);
        valid.map_or_else(|err| refused(&err), quote)
    });
    go.agrees("profiles.slot", |slot| {
        let slot = slot.parse().unwrap();
        let valid = profiles::validate_shortcut_slot(slot);
        let valid = valid.map_or_else(|err| refused(&err), |()| "fine".into());
        format!("{valid} {}", profiles::numbered_desktop_id("p-1", slot))
    });
    go.agrees("profiles.desktop_id", |id| {
        format!(
            "{} {} {}",
            profiles::desktop_slot(id),
            profiles::is_numbered_desktop_id("p-1", id),
            quote(&profiles::numbered_desktop_ref("p-1", id).unwrap_or_default())
        )
    });
    go.agrees("profiles.stale", |_| {
        refused(&Error::stale("desktop", "d-1", 3, 5))
    });
    go.agrees("profiles.refs", |question| {
        let asked: RosterAsked = read(question);
        let profile = Profile {
            id: ProfileID::new(asked.profile.id),
            name: asked.profile.name,
            current_desktop_id: asked.profile.current_desktop_id,
            ..Profile::default()
        };
        let desktops = desktops(asked.desktops);
        let labels = desktops.iter();
        let labels =
            labels.map(|desktop| quote(&profiles::desktop_label(desktop, &desktops)) + "\n");
        let mut out: String = labels.collect();
        writeln!(out, "{}", profiles::desktop_directory(&profile, &desktops)).unwrap();
        for reference in &asked.refs {
            let found = profiles::resolve_desktop_ref(&profile, &desktops, reference);
            let found = found.map_or_else(|err| refused(&err), |desktop| desktop.id.clone());
            writeln!(out, "{}: {found}", quote(reference)).unwrap();
        }
        out
    });
    go.agrees("profiles.home", |question| {
        let tree: Node = read(question);
        let mut out = String::new();
        for tile in tile_leaves(&tree) {
            writeln!(
                out,
                "{} {}",
                tile.tile_id,
                profiles::home_built_in_tile(&tile)
            )
            .unwrap();
        }
        let reset = profiles::reset_home_tree(&tree, counting("n"));
        format!(
            "{out}{}\n{}",
            encode_layout(&reset).unwrap(),
            profiles::home_desktop_id("p-1")
        )
    });
    go.agrees("profiles.built_in_tile", |question| {
        let tile: AskedTile = read(question);
        let tile = TileLeaf {
            tile_id: tile.id,
            tile_kind: tile.kind,
            tile_params: tile.params,
            ..TileLeaf::default()
        };
        profiles::home_built_in_tile(&tile).to_string()
    });
    go.all_asked();
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct MigrationAsked {
    manifest: Manifest,
    current: Option<Vec<AskedDesktop>>,
    plan: Plan,
    launch: Option<BTreeMap<String, bool>>,
}

fn planned(
    name: &str,
    plan: &Plan,
    live: &[GroupState],
    current: &[Desktop],
    launch: &HashSet<String>,
) -> String {
    let mut out = format!("{name} {}\n", told(profilemigration::encode_plan(plan)));
    if let Err(err) = plan.check(live) {
        writeln!(out, "{}", refused(&err)).unwrap();
    }
    let outcome = profilemigration::materialize(plan, live, current, launch, counting("m"));
    let outcome = match outcome {
        Ok(outcome) => outcome,
        Err(err) => return out + &refused(&err) + "\n",
    };
    writeln!(out, "deleted {}", list(&outcome.deleted)).unwrap();
    for desktop in &outcome.desktops {
        let panes = desktop.panes.iter();
        writeln!(
            out,
            "{} {} {} {} {} {} {} {} {} {} {}",
            quote(&desktop.id),
            quote(desktop.profile_id.as_str()),
            quote(&desktop.name),
            desktop.kind,
            desktop.shortcut_slot,
            quote(&desktop.order_key),
            quote(&desktop.active_pane_id),
            quoted(&desktop.focus_history),
            desktop.revision,
            list(panes.map(|pane| format!("{}@{}", pane.pane_id, pane.desktop_id))),
            outlined(&desktop.tree)
        )
        .unwrap();
    }
    out
}

#[test]
fn a_migration_is_planned_and_made_as_gos_is() {
    let mut go = Go::read("profilemigration.");
    go.agrees_by(
        "profilemigration.plan",
        |question| {
            let asked: MigrationAsked = read(question);
            let current = desktops(asked.current);
            let launch: HashSet<String> = asked.launch.unwrap_or_default().into_keys().collect();
            let live = profilemigration::live_groups(&asked.manifest, &current);
            let mut out = String::new();
            for state in &live {
                writeln!(
                    out,
                    "{} {} {} {}",
                    state.group.id,
                    state.leaf_count(),
                    list(state.panes.iter().map(|pane| &pane.pane_id)),
                    outlined(&state.tree)
                )
                .unwrap();
            }
            let plan = &asked.plan;
            for (name, plan) in [
                ("asked", plan),
                ("initial", &profilemigration::initial_plan(&asked.manifest)),
                ("retired", &plan.retire(&live)),
                ("reconciled", &plan.reconcile(&current)),
                ("both", &plan.reconcile(&current).retire(&live)),
            ] {
                out += &planned(name, plan, &live, &current, &launch);
            }
            out
        },
        but_for_null_lists,
    );
    go.agrees_by(
        "profilemigration.stored",
        |raw| {
            let manifest = profilemigration::decode_manifest(raw);
            let plan = profilemigration::decode_plan(raw);
            let (Ok(manifest), Ok(plan)) = (&manifest, &plan) else {
                return format!("{} {}", manifest.is_err(), plan.is_err());
            };
            told(profilemigration::encode_manifest(manifest))
                + &told(profilemigration::encode_plan(plan))
        },
        but_for_null_lists,
    );
    go.all_asked();
}
