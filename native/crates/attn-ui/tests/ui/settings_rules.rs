//! The rules the blocks hold for the Settings pages, read from the gallery's stories.

use attn_ui::system::TextInput;
use rune::render::Kind;
use rune::{App, AppSpec, Cx, El, Env, Runtime, TextEdit};

const SCALE: f32 = 2.0;
#[derive(Default)]
struct Sibling {
    notice: bool,
    list: bool,
    on: bool,
}

fn sibling_view(state: &Sibling, cx: &mut Cx<Sibling>) -> El {
    use attn_ui::blocks::{Actions, Block, Notice, Page, Section, SettingRow};
    use attn_ui::system::{Beside, Button, Type, switch, words};
    let t = attn_ui::colors::scheme_for(None)
        .colors(cx.system_dark())
        .ui;
    let mut section = Section::new("section", "Pairing");
    if state.notice {
        section =
            section.push(Notice::warn("notice", "The code expired; show a new one.").build(&t));
    }
    if state.list {
        section = section.push(Block::custom(
            "list.block",
            words("A list that comes and goes", Type::Body, t.text_primary),
        ));
    }
    let section = section
        .push(Block::custom(
            "code.block",
            Button::new("Copy")
                .on_press(|_: &mut Sibling, _: &mut rune::Tx| {})
                .build(&t)
                .key("copy")
                .into(),
        ))
        .push(
            Actions::new("actions")
                .push(
                    Button::new("Pair")
                        .on_press(|_: &mut Sibling, _: &mut rune::Tx| {})
                        .build(&t)
                        .key("pair"),
                )
                .build(),
        )
        .push(
            SettingRow::new(
                "row",
                "Auto-approve",
                "Changed here or by another client.",
                switch(
                    "switch",
                    "Auto-approve",
                    state.on,
                    Beside::Nothing,
                    false,
                    &t,
                    |state: &mut Sibling, _: &mut rune::Tx| state.on = !state.on,
                ),
            )
            .build(&t),
        )
        .build(&t);
    Page::new().push(section).build("page", &t)
}

fn sibling(dark: bool) -> Runtime<Sibling> {
    crate::no_system_fonts();
    let mut rt = App::new(AppSpec {
        fonts: attn_ui::FONTS,
        families: attn_ui::FAMILIES,
        ..AppSpec::new("sibling", (600.0, 400.0), Sibling::default, sibling_view)
    })
    .headless_runtime((600.0, 400.0), Env::new(dark, SCALE));
    while rt.frame(1.0 / 60.0) {}
    rt
}

fn focused(rt: &Runtime<Sibling>) -> Option<String> {
    rt.elements()
        .into_iter()
        .find(|e| e.focused)
        .and_then(|e| e.key)
}

#[test]
fn a_focused_control_keeps_the_keyboard_when_a_block_appears_or_goes_above_it() {
    for (focus, above) in [("pair", "a notice"), ("copy", "a custom block")] {
        let mut rt = sibling(true);
        rt.update(move |_, tx| tx.focus(focus, true));
        while rt.frame(1.0 / 60.0) {}
        assert_eq!(focused(&rt).as_deref(), Some(focus));
        for shown in [true, false] {
            let custom = above == "a custom block";
            rt.update(move |state, _| {
                if custom {
                    state.list = shown;
                } else {
                    state.notice = shown;
                }
            });
            rt.frame(1.0 / 60.0);
            assert_eq!(
                focused(&rt).as_deref(),
                Some(focus),
                "{above} {} above {focus}",
                if shown { "appears" } else { "goes" }
            );
        }
    }
}

fn glyphs_in(rt: &Runtime<()>, rect: [f32; 4]) -> Vec<[f32; 4]> {
    let [x, y, w, h] = rect.map(|v| v * SCALE);
    rt.instances
        .iter()
        .filter(|i| i.kind() == Some(Kind::Glyph))
        .map(|i| i.rect)
        .filter(|g| {
            g[0] >= x && g[0] + g[2] <= x + w + 1.0 && g[1] >= y && g[1] + g[3] <= y + h + 1.0
        })
        .collect()
}

fn sections_view(_: &(), cx: &mut Cx<()>) -> El {
    use attn_ui::blocks::{Page, Section};
    let t = attn_ui::colors::scheme_for(None)
        .colors(cx.system_dark())
        .ui;
    Page::new()
        .push(Section::new("plain", "Pairing").build(&t))
        .push(Section::new("adding", "Add an outpost").form().build(&t))
        .push(
            Section::new("codex", "Codex")
                .region("Codex models")
                .build(&t),
        )
        .build("page", &t)
}

fn sections() -> Runtime<()> {
    crate::no_system_fonts();
    let mut rt = App::new(AppSpec {
        fonts: attn_ui::FONTS,
        families: attn_ui::FAMILIES,
        ..AppSpec::new("sections", (600.0, 400.0), || (), sections_view)
    })
    .headless_runtime((600.0, 400.0), Env::new(true, SCALE));
    while rt.frame(1.0 / 60.0) {}
    rt
}

#[test]
fn a_sections_title_is_a_heading_under_the_pages() {
    let rt = sections();
    for (key, title) in [
        ("plain", "Pairing"),
        ("adding", "Add an outpost"),
        ("codex", "Codex"),
    ] {
        let heading = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some(format!("{key}.heading").as_str()))
            .unwrap_or_else(|| panic!("no heading for {key}"));
        assert_eq!(
            (heading.role, heading.label),
            ("heading", Some(title.into()))
        );
    }
}

const MARKED: &str = "a `b` *c* _d_ \\`e\\`";

/// Every block that takes text, keyed `key`, saying `said`.
fn every_block(
    key: &str,
    said: attn_ui::system::Said,
    t: &attn_ui::Tokens,
    cx: &Cx<()>,
) -> Vec<El> {
    use attn_ui::blocks::{Banner, BannerTone, Inspector};
    use attn_ui::system::{
        Button, Choice, GroupHead, Segment, Segmented, Type, expander, keys_hint,
    };
    let held = |name: &str, e: El| rune::col().key(format!("{key}.{name}")).child(e);
    use attn_ui::blocks::{
        Disclosure, Facts, Field, Head, List, Notice, Page, Prose, Refusal, Section, SettingGroup,
        SettingItem, SettingRow, Status,
    };
    use attn_ui::system::{ListRow, Tone, disclosure, tag, words};
    let page = |name: &str, block: attn_ui::blocks::Block| {
        Page::new().push(block).build(format!("{key}.{name}"), t)
    };
    let refusal = Refusal::new(format!("{key}.refusal.line"), said.clone()).build(t);
    vec![
        page(
            "section",
            Section::new(format!("{key}.section.part"), said.clone()).build(t),
        ),
        page(
            "aside",
            Section::new(format!("{key}.aside.part"), "Title")
                .aside(said.clone())
                .build(t),
        ),
        page(
            "notice",
            Notice::warn(format!("{key}.notice.line"), said.clone()).build(t),
        ),
        page(
            "status",
            Status::new(format!("{key}.status.line"), said.clone(), true).build(t),
        ),
        page(
            "refusal",
            attn_ui::blocks::Block::custom(format!("{key}.refusal.slot"), refusal),
        ),
        page(
            "prose",
            Prose::hint(format!("{key}.prose.line"), said.clone()).build(t),
        ),
        page(
            "facts",
            Facts::new(format!("{key}.facts.list"))
                .fact(format!("{key}.facts.fact"), "Path", said.clone())
                .build(t),
        ),
        page(
            "field",
            Field::new(format!("{key}.field.part"), "Name")
                .value(said.clone())
                .build(t),
        ),
        page(
            "settinggroup",
            SettingGroup::new(format!("{key}.settinggroup.part"), said.clone())
                .row(SettingItem::fact(
                    format!("{key}.settinggroup.fact"),
                    "Label",
                    "Value",
                ))
                .build(t),
        ),
        page(
            "settingitem",
            SettingGroup::untitled(format!("{key}.settingitem.part"), "Settings")
                .row(SettingItem::new(
                    format!("{key}.settingitem.row"),
                    said.clone(),
                    words("x", attn_ui::system::Type::Small, t.text_primary),
                ))
                .build(t),
        ),
        page(
            "settingfact",
            SettingGroup::untitled(format!("{key}.settingfact.part"), "Status")
                .row(SettingItem::fact(
                    format!("{key}.settingfact.row"),
                    "Path",
                    said.clone(),
                ))
                .build(t),
        ),
        page(
            "settingstacked",
            SettingGroup::untitled(format!("{key}.settingstacked.part"), "Stacked")
                .row(SettingItem::stacked(
                    format!("{key}.settingstacked.row"),
                    said.clone(),
                    Prose::hint(format!("{key}.settingstacked.body"), "Body").build(t),
                ))
                .build(t),
        ),
        page(
            "row",
            SettingRow::new(
                format!("{key}.row.part"),
                said.clone(),
                "Copy",
                words("x", attn_ui::system::Type::Small, t.text_primary),
            )
            .build(t),
        ),
        page(
            "list",
            List::new(format!("{key}.list.part"), "List")
                .empty(format!("{key}.list.empty"), said.clone(), None)
                .build(t),
        ),
        page(
            "disclosure",
            Disclosure::new(
                format!("{key}.disclosure.part"),
                said.clone(),
                false,
                |_: &mut (), _| {},
            )
            .build(t),
        ),
        Page::new()
            .head(Head::new(format!("{key}.head.title"), said.clone()))
            .build(format!("{key}.head"), t),
        rune::col().key(format!("{key}.listrow")).child(
            ListRow::new(format!("{key}.listrow.row"), "row")
                .title(said.clone())
                .build(t),
        ),
        rune::col().key(format!("{key}.subtitle")).child(
            ListRow::new(format!("{key}.subtitle.row"), "row")
                .title("Row")
                .subtitle(said.clone(), t)
                .build(t),
        ),
        rune::col().key(format!("{key}.tag")).child(El::from(tag(
            format!("{key}.tag.word"),
            said.clone(),
            Tone::Neutral,
            t,
        ))),
        rune::col()
            .key(format!("{key}.control"))
            .child(El::from(disclosure(
                format!("{key}.control.line"),
                said.clone(),
                false,
                None,
                &[],
                false,
                false,
                t,
                |_: &mut (), _| {},
            ))),
        held(
            "banner",
            Banner::new(format!("{key}.banner.bar"), "Banner", BannerTone::Calm)
                .says(format!("{key}.banner.said"), said.clone())
                .build(t, cx),
        ),
        held(
            "bannernote",
            Banner::new(format!("{key}.bannernote.bar"), "Banner", BannerTone::Calm)
                .says(format!("{key}.bannernote.said"), "Sentence")
                .note(format!("{key}.bannernote.note"), said.clone())
                .build(t, cx),
        ),
        held(
            "inspector",
            Inspector::new(format!("{key}.inspector.column"), said.clone())
                .build(t)
                .h(160.0),
        ),
        held(
            "listnote",
            ListRow::note(
                format!("{key}.listnote.line"),
                said.clone(),
                Type::Body,
                t.text_primary,
                None,
                t,
            ),
        ),
        held("button", El::from(Button::new(said.clone()).build(t))),
        held(
            "segment",
            El::from(
                Segmented::new(format!("{key}.segment.group"), "Segments")
                    .option(Segment::new(format!("{key}.segment.one"), said.clone()))
                    .build(t),
            ),
        ),
        held(
            "choice",
            El::from(
                Choice::new(format!("{key}.choice.one"), said.clone()).build(
                    (0, 1),
                    t,
                    |_: &mut (), _| {},
                ),
            ),
        ),
        held(
            "choicenote",
            El::from(
                Choice::new(format!("{key}.choicenote.one"), "Name")
                    .note(said.clone())
                    .build((0, 1), t, |_: &mut (), _| {}),
            ),
        ),
        held(
            "expander",
            El::from(expander(
                format!("{key}.expander.control"),
                said.clone(),
                false,
                false,
                t,
                |_: &mut (), _| {},
            )),
        ),
        held(
            "grouphead",
            GroupHead::new(format!("{key}.grouphead.head"), "Group")
                .name(said.clone())
                .build(t),
        ),
        held(
            "groupsection",
            GroupHead::new(format!("{key}.groupsection.head"), "Group")
                .section(said.clone())
                .build(t),
        ),
        held("keyshint", keys_hint(["K"], said.clone(), t)),
        page(
            "listheading",
            List::new(format!("{key}.listheading.list"), said.clone())
                .heading()
                .row(
                    ListRow::new(format!("{key}.listheading.row"), "Row")
                        .still()
                        .title("Row")
                        .build(t),
                )
                .build(t),
        ),
    ]
}

const BLOCKS: [&str; 33] = [
    "section",
    "aside",
    "notice",
    "status",
    "refusal",
    "prose",
    "facts",
    "field",
    "settinggroup",
    "settingitem",
    "settingfact",
    "settingstacked",
    "row",
    "list",
    "disclosure",
    "head",
    "listrow",
    "subtitle",
    "tag",
    "control",
    "banner",
    "bannernote",
    "inspector",
    "listnote",
    "button",
    "segment",
    "choice",
    "choicenote",
    "expander",
    "grouphead",
    "groupsection",
    "keyshint",
    "listheading",
];

fn every_block_view(_: &(), cx: &mut Cx<()>) -> El {
    let t = attn_ui::colors::scheme_for(None)
        .colors(cx.system_dark())
        .ui;
    let data = attn_ui::system::Said::from(MARKED.to_owned());
    let plain = attn_ui::system::Said::from(MARKED.replace('`', ""));
    rune::col()
        .w_full()
        .children(every_block("data", data, &t, cx))
        .children(every_block("plain", plain, &t, cx))
        .children(every_block("copy", MARKED.into(), &t, cx))
}

#[test]
fn every_block_draws_and_reads_text_from_data_as_written_and_parses_its_own_copy() {
    let size = (900.0, 9000.0);
    crate::no_system_fonts();
    let mut rt = App::new(AppSpec {
        fonts: attn_ui::FONTS,
        families: attn_ui::FAMILIES,
        ..AppSpec::new("every block", size, || (), every_block_view)
    })
    .headless_runtime(size, Env::new(true, SCALE));
    while rt.frame(1.0 / 60.0) {}
    let all = rt.elements();
    let rect = |key: &str| {
        all.iter()
            .find(|e| e.key.as_deref() == Some(key))
            .unwrap_or_else(|| panic!("no {key}"))
            .rect
    };
    let glyphs = |key: &str| glyphs_in(&rt, rect(key)).len();
    let inside = |outer: [f32; 4], inner: [f32; 4]| {
        inner[0] >= outer[0] - 0.5
            && inner[1] >= outer[1] - 0.5
            && inner[0] + inner[2] <= outer[0] + outer[2] + 0.5
            && inner[1] + inner[3] <= outer[1] + outer[3] + 0.5
    };
    let backticks = MARKED.matches('`').count();
    for block in BLOCKS {
        let (data, plain, copy) = (
            glyphs(&format!("data.{block}")),
            glyphs(&format!("plain.{block}")),
            glyphs(&format!("copy.{block}")),
        );
        assert_eq!(
            data - plain,
            backticks,
            "{block} draws {data} glyphs for {MARKED:?} as data and {plain} without its backticks"
        );
        assert!(
            copy <= plain,
            "{block} draws {copy} glyphs for {MARKED:?} as its own copy, so it did not read its backticks"
        );
        let outer = rect(&format!("data.{block}"));
        assert!(
            all.iter()
                .any(|e| e.label.as_deref().is_some_and(|l| l.contains(MARKED))
                    && inside(outer, e.rect)),
            "{block} is not read as {MARKED:?}"
        );
    }
}

fn unavailable_view(edit: &TextEdit, cx: &mut Cx<TextEdit>) -> El {
    use attn_ui::system::{FieldState, area_box, code_box, line_box, number_box};
    let t = attn_ui::colors::scheme_for(None)
        .colors(cx.system_dark())
        .ui;
    let input = || TextInput::new(edit).on_edit(|edit: &mut TextEdit| edit);
    let area = attn_ui::system::text_area(edit).on_edit(|edit: &mut TextEdit| edit);
    let off = FieldState::Disabled;
    rune::col().children([
        El::from(line_box(input(), off, &t).key("line")),
        El::from(code_box(input(), off, &t).key("code")),
        El::from(number_box(input(), off, &t).key("number")),
        El::from(area_box(area, off, &t).key("area")),
    ])
}

fn empty_fields_view(edit: &TextEdit, cx: &mut Cx<TextEdit>) -> El {
    use attn_ui::system::{FieldState, area_box, written_box};
    let t = attn_ui::colors::scheme_for(None)
        .colors(cx.system_dark())
        .ui;
    let area = attn_ui::system::text_area(edit).on_edit(|edit: &mut TextEdit| edit);
    rune::col().children([
        El::from(area_box(area, FieldState::Ready, &t).key("area")),
        El::from(written_box(rune::el(), false, &t).key("written")),
    ])
}

#[test]
fn an_editor_that_draws_its_own_words_stands_in_the_box_of_a_field_of_several_lines() {
    let mut rt = App::new(AppSpec {
        fonts: attn_ui::FONTS,
        families: attn_ui::FAMILIES,
        ..AppSpec::new(
            "empty fields",
            (300.0, 300.0),
            TextEdit::default,
            empty_fields_view,
        )
    })
    .headless_runtime((300.0, 300.0), Env::new(true, SCALE));
    rt.frame(0.0);
    let mut drawn = |key: &str| {
        let drawn = rt.capture_subtree_pixels(key).expect("it draws");
        drawn.to_rgba().expect("pixels")
    };
    assert!(drawn("area") == drawn("written"));
}

#[test]
fn an_unavailable_field_draws_at_half_strength_whatever_it_holds() {
    let mut rt = App::new(AppSpec {
        fonts: attn_ui::FONTS,
        families: attn_ui::FAMILIES,
        ..AppSpec::new(
            "unavailable",
            (700.0, 500.0),
            || TextEdit::new("12"),
            unavailable_view,
        )
    })
    .headless_runtime((700.0, 500.0), Env::new(true, SCALE));
    rt.frame(0.0);
    let drawn = rt.elements();
    for key in ["line", "code", "number", "area"] {
        let field = (drawn.iter())
            .find(|e| e.key.as_deref() == Some(key))
            .unwrap_or_else(|| panic!("no field {key}"));
        let strengths: Vec<f32> = (drawn.iter())
            .filter(|e| e.path.starts_with(&field.path))
            .map(|e| e.layer_opacity)
            .collect();
        assert!(strengths.iter().all(|s| *s == 0.5), "{key}: {strengths:?}");
    }
}

#[test]
fn a_setting_group_heading_is_level_2_and_controls_fit_inside_the_card_at_narrow_widths() {
    use attn_ui::blocks::{Block, Notice, Page, SettingGroup, SettingItem};
    use attn_ui::system::{Beside, Button, Size, Type, switch, words};
    crate::no_system_fonts();
    let view = |_: &(), cx: &mut Cx<()>| {
        let t = attn_ui::colors::scheme_for(None)
            .colors(cx.system_dark())
            .ui;
        let group = SettingGroup::new("routing", "Routing")
            .region("Routing models")
            .list_keyed("routing.items", "Routing")
            .control(
                Button::new("Test all")
                    .size(Size::Compact)
                    .on_press(|_: &mut (), _: &mut rune::Tx| {})
                    .build(&t)
                    .key("routing.test"),
            )
            .row(
                SettingItem::item("routing.0", "typesafe/jev-latest")
                    .lead(words("1", Type::Mono, t.text_tertiary).a11y_hidden())
                    .title_el(
                        words("typesafe/jev-latest", Type::Mono, t.text_primary)
                            .key("routing.0.name")
                            .label("typesafe/jev-latest")
                            .wrap_anywhere(),
                    )
                    .actions([Button::new("Remove")
                        .size(Size::Compact)
                        .on_press(|_: &mut (), _: &mut rune::Tx| {})
                        .build(&t)
                        .key("routing.0.remove")
                        .into()])
                    .under_panel([Block::custom(
                        "routing.0.save.block",
                        Button::new("Save")
                            .on_press(|_: &mut (), _: &mut rune::Tx| {})
                            .build(&t)
                            .key("routing.0.save")
                            .into(),
                    )])
                    .under_blocks([Notice::error("routing.0.err", "Bad model").build(&t)]),
            )
            .row(
                SettingItem::new(
                    "routing.switch",
                    "Generate activity lines",
                    switch(
                        "routing.switch.ctrl",
                        "Generate activity lines",
                        true,
                        Beside::Nothing,
                        false,
                        &t,
                        |_: &mut (), _: &mut rune::Tx| {},
                    ),
                )
                .dimmed(true),
            )
            .row(SettingItem::block(
                "routing.block",
                Notice::warn("routing.block.notice", "Fallback").build(&t),
            ))
            .build(&t);
        Page::new().push(group).build("page", &t)
    };
    for width in [800.0, 334.0] {
        let mut rt = App::new(AppSpec {
            fonts: attn_ui::FONTS,
            families: attn_ui::FAMILIES,
            ..AppSpec::new("setting-group", (width, 600.0), || (), view)
        })
        .headless_runtime((width, 600.0), Env::new(true, SCALE));
        while rt.frame(1.0 / 60.0) {}
        let all = rt.elements();
        let find = |key: &str| {
            all.iter()
                .find(|e| e.key.as_deref() == Some(key))
                .unwrap_or_else(|| panic!("width {width}: no {key}"))
        };
        let heading = find("routing.heading");
        assert_eq!(
            (heading.role, heading.label.as_deref()),
            ("heading", Some("Routing"))
        );
        let group = find("routing");
        assert_eq!(
            (group.role, group.label.as_deref()),
            ("region", Some("Routing models"))
        );
        let list = find("routing.items");
        assert_eq!(list.role, "list");
        assert_eq!(find("routing.switch").layer_opacity, 0.5);
        for key in [
            "routing.test",
            "routing.0.remove",
            "routing.0.save",
            "routing.switch.ctrl",
            "routing.block.notice",
        ] {
            let el = find(key);
            assert!(
                el.rect[0] >= group.rect[0] - 0.5
                    && el.rect[0] + el.rect[2] <= group.rect[0] + group.rect[2] + 0.5,
                "width {width}: {key} {:?} overflows group {:?}",
                el.rect,
                group.rect
            );
        }
        let save = all
            .iter()
            .position(|e| e.key.as_deref() == Some("routing.0.save"))
            .unwrap();
        let mut parent = all[save].parent;
        let mut item = None;
        while let Some(p) = parent {
            if all[p].role == "listitem" {
                item = Some(&all[p]);
                break;
            }
            parent = all[p].parent;
        }
        assert_eq!(
            item.and_then(|e| e.label.as_deref()),
            Some("typesafe/jev-latest"),
            "controls inside under_panel belong to their listitem"
        );
    }
}
