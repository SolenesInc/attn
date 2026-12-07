//! The rules a chat's rows hold, read from the gallery's chat story.

use attn_ui::system::{Type, width_of};
use rune::{App, AppSpec, Cx, El, ElementInfo, Env, Runtime, el};

const WINDOW: (f32, f32) = (1000.0, 900.0);

fn view(_: &(), _: &mut Cx<()>) -> El {
    el()
}

fn story(dark: bool, variant: &str) -> Runtime<()> {
    story_of("Blocks/Chat", dark, variant)
}

fn story_of(name: &str, dark: bool, variant: &str) -> Runtime<()> {
    crate::no_system_fonts();
    let mut rt = App::new(AppSpec {
        fonts: attn_ui::FONTS,
        families: attn_ui::FAMILIES,
        ..AppSpec::new("chat-rules", WINDOW, || (), view)
    })
    .playground(attn_ui::playground::<()>().enabled(true))
    .headless_runtime(WINDOW, Env::new(dark, 2.0));
    rt.frame(0.0);
    rt.open_playground(name, Some(variant));
    rt.frame(0.0);
    rt
}

fn descendants(rt: &Runtime<()>, key: &str) -> Vec<ElementInfo> {
    let outer = rt
        .playground_element(key)
        .unwrap_or_else(|| panic!("no element {key} on the stage"));
    let all = rt.elements();
    let within = |e: &ElementInfo| {
        let mut at = e.parent;
        while let Some(p) = at {
            if all[p].path == outer.path {
                return true;
            }
            at = all[p].parent;
        }
        false
    };
    all.iter().filter(|e| within(e)).cloned().collect()
}

fn rect(rt: &Runtime<()>, key: &str) -> [f32; 4] {
    rt.playground_element(key)
        .unwrap_or_else(|| panic!("no element {key} on the stage"))
        .rect
}

const VARIANTS: [&str; 5] = ["Rest", "Long", "Narrow", "Narrow long", "Smallest long"];

#[test]
fn new_chat_blocks_hold_their_geometry_in_dark_and_light_at_every_width() {
    for dark in [true, false] {
        for variant in VARIANTS {
            let rt = story(dark, variant);
            let rows = rect(&rt, "chat");
            let rail = rect(&rt, "chat.work.rail");
            assert!(
                (rail[2] - 14.0).abs() < 0.5,
                "{variant} dark={dark}: collapse rail is 14pt wide, {rail:?}"
            );
            let lane = rect(&rt, "chat.status_lane");
            assert!(
                (lane[3] - 24.0).abs() < 0.5,
                "{variant} dark={dark}: status lane holds 24pt height, {lane:?}"
            );
            let inbound = rect(&rt, "chat.inbound");
            assert!(
                inbound[0] + inbound[2] <= rows[0] + rows[2] + 0.5,
                "{variant} dark={dark}: inbound pill stays inside rows, {inbound:?} in {rows:?}"
            );
            let dock = rect(&rt, "chat.dock");
            for key in ["chat.queue_tray", "chat.stash_menu"] {
                let card = rect(&rt, key);
                assert!(
                    card[0] >= dock[0] - 0.5 && card[0] + card[2] <= dock[0] + dock[2] + 0.5,
                    "{variant} dark={dark}: {key} stays inside dock, {card:?} in {dock:?}"
                );
            }
        }
    }
}

#[test]
fn an_open_calls_change_and_output_lines_are_drawn_whole_at_every_width() {
    for variant in VARIANTS {
        let rt = story(true, variant);
        let open = rect(&rt, "chat.edit.open");
        let printed = descendants(&rt, "chat.edit.open")
            .into_iter()
            .filter(|e| e.text.is_some())
            .filter(|e| {
                !descendants(&rt, "chat.edit")
                    .iter()
                    .any(|l| l.path == e.path)
            })
            .collect::<Vec<_>>();
        assert!(!printed.is_empty(), "{variant}: the open call prints lines");
        let line = printed.iter().map(|e| e.rect[3]).fold(f32::MAX, f32::min);
        for said in printed {
            let text = said.text.clone().unwrap_or_default();
            let one_line = said.rect[3] < 1.5 * line;
            assert!(
                !one_line || width_of(text.clone(), Type::Mono) <= said.rect[2] + 0.5,
                "{variant}: {text:?} needs {} points on one line and has {}",
                width_of(text.clone(), Type::Mono),
                said.rect[2]
            );
            assert!(
                said.rect[0] + said.rect[2] <= open[0] + open[2] + 0.5,
                "{variant}: {text:?} ends past its open call"
            );
        }
    }
}

#[test]
fn a_setup_stands_within_its_pane_with_its_lines_centred_and_each_line_whole() {
    let (_, _, states) = attn_ui::chat_gallery::CHAT_SUBJECTS
        .iter()
        .find(|(story, _, _)| *story == "Blocks/Setup")
        .expect("the setup's story is a chat subject");
    for dark in [true, false] {
        for variant in ["Rest", "Long"].iter().chain(states.iter()) {
            let rt = story_of("Blocks/Setup", dark, variant);
            let pane = rect(&rt, "setup.stage");
            if *variant != "Terminal" {
                let lines = rect(&rt, "setup.lines");
                assert!(
                    lines[2] < pane[2] - 1.0,
                    "{variant}: the lines {lines:?} stand narrower than the pane {pane:?}"
                );
                let middle = |r: [f32; 4]| r[0] + r[2] / 2.0;
                assert!(
                    (middle(lines) - middle(pane)).abs() < 0.5,
                    "{variant}: the lines {lines:?} centred in the pane {pane:?}"
                );
            }
            let parts = descendants(&rt, "setup.stage");
            let line = parts
                .iter()
                .filter(|e| e.text.is_some())
                .map(|e| e.rect[3])
                .fold(f32::MAX, f32::min);
            for part in parts {
                let r = part.rect;
                assert!(
                    r[0] >= pane[0] - 0.5
                        && r[1] >= pane[1] - 0.5
                        && r[0] + r[2] <= pane[0] + pane[2] + 0.5
                        && r[1] + r[3] <= pane[1] + pane[3] + 0.5,
                    "{variant}: {:?} at {r:?} stands outside the pane {pane:?}",
                    part.key
                );
                let Some(text) = part
                    .text
                    .clone()
                    .filter(|text| r[3] < 1.5 * line && text.chars().any(char::is_alphanumeric))
                else {
                    continue;
                };
                assert!(
                    width_of(text.clone(), Type::Small) <= r[2] + 0.5,
                    "{variant}: {text:?} is cut to {} points",
                    r[2]
                );
            }
        }
    }
}

#[test]
fn a_call_line_stands_one_line_high_with_its_mark_at_its_end_however_long_its_subject() {
    for dark in [true, false] {
        for variant in VARIANTS {
            let rt = story(dark, variant);
            for key in ["chat.read", "chat.edit", "chat.running", "chat.waiting"] {
                let line = rect(&rt, key);
                assert!(
                    (line[3] - 24.0).abs() < 0.5,
                    "{variant} {key}: one 24-point line, {line:?}"
                );
                let parts = children(&rt, key);
                let right = parts
                    .iter()
                    .map(|p| p.rect[0] + p.rect[2])
                    .fold(0.0, f32::max);
                assert!(
                    right <= line[0] + line[2] + 0.5,
                    "{variant} {key}: nothing past the line's end"
                );
                let last = parts
                    .iter()
                    .max_by(|a, b| a.rect[0].total_cmp(&b.rect[0]))
                    .unwrap();
                assert!(
                    (last.rect[0] + last.rect[2] - (line[0] + line[2])).abs() < 0.5,
                    "{variant} {key}: the mark ends the line"
                );
            }
        }
    }
}

#[test]
fn a_job_line_stands_one_line_high_with_its_stop_whole_at_its_end_however_long_its_title() {
    for dark in [true, false] {
        for variant in VARIANTS {
            let rt = story(dark, variant);
            let list = rect(&rt, "chat.jobs");
            for key in ["chat.job.dev", "chat.job.site", "chat.job.scout"] {
                let line = rect(&rt, key);
                assert!(
                    (line[3] - 32.0).abs() < 0.5,
                    "{variant} {key}: a 24-point line in its row's inset, {line:?}"
                );
                assert!(
                    line[0] >= list[0] - 0.5 && line[0] + line[2] <= list[0] + list[2] + 0.5,
                    "{variant} {key}: {line:?} stands within its list {list:?}"
                );
                let stop = rect(&rt, &format!("{key}.stop"));
                assert!(
                    stop[2] >= width_of("Stop".to_owned(), Type::Small)
                        && stop[0] + stop[2] <= line[0] + line[2] + 0.5,
                    "{variant} {key}: its stop {stop:?} is whole and ends within the line {line:?}"
                );
            }
        }
    }
}

fn children(rt: &Runtime<()>, key: &str) -> Vec<ElementInfo> {
    let outer = rt
        .playground_element(key)
        .unwrap_or_else(|| panic!("no element {key} on the stage"));
    let all = rt.elements();
    all.iter()
        .filter(|e| e.parent.is_some_and(|p| all[p].path == outer.path))
        .cloned()
        .collect()
}
