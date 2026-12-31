use std::fmt::Write;
use std::os::unix::fs::PermissionsExt;

use attn_garden::crew::{self, *};
use attn_rt::files::here;
use attn_rt::golang::{self, quote};
use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use resvg::tiny_skia::Pixmap;
use serde::Deserialize;

use super::*;

fn verdict(checked: Result<(), String>) -> String {
    let told = |err| format!("error: unclassified: {err}");
    checked.map_or_else(told, |()| "fine".into())
}

fn kept_icon(raw: &str) -> String {
    let icon = parse_icon(raw);
    icon.map_or_else(
        |err| format!("error: unclassified: {err}"),
        |icon| quote(&icon),
    )
}

fn svg_of(raw: &str) -> String {
    parse_icon_svg(raw).map_or_else(|err| err, |icon| icon.svg)
}

/// What the renderer that drew the stored pictures did otherwise than SVG says.
const OKSVG_STRAYS: [&str; 4] = [" stroke=", "fill-rule", "rgba(", "rgb(10%, 20"];

/// How far apart two pictures are: the mean over all pixels and channels, and the worst pixel, of 255.
fn apart(here: &Pixmap, go: &Pixmap) -> (f64, u8) {
    assert_eq!((here.width(), here.height()), (go.width(), go.height()));
    let each = here
        .data()
        .iter()
        .zip(go.data())
        .map(|(a, b)| a.abs_diff(*b));
    let (sum, worst) = each.fold((0_u64, 0), |(sum, worst), by| {
        (sum + u64::from(by), worst.max(by))
    });
    (sum as f64 / here.data().len() as f64, worst)
}

#[test]
fn icons_are_kept_and_drawn_as_gos_are() {
    let mut go = Go::read("crew.icon");
    go.agrees_by(
        "crew.icon_picture",
        |raw| {
            let icon = parse_icon_svg(raw).unwrap();
            icon.svg + "\n" + &BASE64_STANDARD.encode(icon.png)
        },
        |here, go| {
            let picture = |told: &str| {
                let (svg, png) = told.rsplit_once('\n').unwrap();
                let png = BASE64_STANDARD.decode(png).unwrap();
                (svg.to_string(), Pixmap::decode_png(&png).unwrap())
            };
            let ((svg, here), (go_svg, go)) = (picture(here), picture(go));
            let (mean, worst) = apart(&here, &go);
            let close = mean < 0.3 && worst <= 40;
            assert_eq!(
                close,
                !OKSVG_STRAYS.iter().any(|part| svg.contains(part)),
                "{mean} {worst} {svg}"
            );
            svg == go_svg
        },
    );
    go.agrees("crew.icon_refused", |raw| {
        let icon = parse_icon_svg(raw);
        icon.map_or_else(
            |err| format!("error: {err}"),
            |icon| format!("drawn: {}", icon.svg),
        )
    });
    go.agrees("crew.icon_large", |_| {
        let spaces = " ".repeat(attn_protocol::go_values::MAX_ICON_SVG_BYTES as usize);
        svg_of(&format!(r#"<svg viewBox="0 0 1 1">{spaces}</svg>"#))
    });
    go.agrees_by("crew.icon_paint", |paint| {
        let paint = paint.replace('"', "&quot;");
        let styled = format!(
            r#"<svg viewBox="0 0 9 9"><path style="fill:{paint};color:{paint};stop-color:{paint}"/></svg>"#
        );
        let filled = format!(r#"<svg viewBox="0 0 9 9"><path fill="{paint}" clip-path="{paint}"/></svg>"#);
        [styled, filled].map(|raw| told(parse_icon_svg(&raw).map(|icon| icon.svg))).join("\n")
    }, |here, go| {
        let drawn_only_here = |here: &str, go: &str| {
            go.starts_with("error: attn cannot draw this SVG") && !here.starts_with("error")
        };
        here.lines().zip(go.lines()).all(|(here, go)| here == go || drawn_only_here(here, go))
    });
    go.agrees("crew.icon_arcs", |path| {
        let raw = format!(r#"<svg viewBox="0 0 24 24"><path d="{path}"/></svg>"#);
        told(parse_icon_svg(&raw).map(|icon| icon.svg))
    });
    go.agrees("crew.icon", kept_icon);
    go.all_asked();
}

/// The colour and the alpha of a pixel of an icon as large as its picture.
fn pixel(shapes: &str, x: u32, y: u32) -> [u8; 4] {
    let svg = format!(r#"<svg viewBox="0 0 48 48">{shapes}</svg>"#);
    let icon = parse_icon_svg(&svg).unwrap();
    let picture = Pixmap::decode_png(&icon.png).unwrap();
    let color = picture.pixel(x, y).unwrap().demultiply();
    [color.red(), color.green(), color.blue(), color.alpha()]
}

#[test]
fn what_oksvg_draws_otherwise_is_drawn_as_svg_says() {
    const EMPTY: [u8; 4] = [0; 4];
    let line = r##"<path d="M8 24H40" stroke="#12f" stroke-width="8"/>"##;
    let painted = [17, 34, 255, 255];
    let across = [19, 20, 27, 28].map(|y| pixel(line, 24, y));
    assert_eq!(across, [EMPTY, painted, painted, EMPTY]);
    assert_eq!(pixel(line, 6, 24), EMPTY);
    let round = line.replace("/>", r#" stroke-linecap="round"/>"#);
    assert_eq!(pixel(&round, 6, 24), painted);
    let hole = r#"<path fill-rule="evenodd" d="M4 4h40v40H4zM16 16h16v16H16z"/>"#;
    assert_eq!(pixel(hole, 8, 8), [0, 0, 0, 255]);
    assert_eq!(pixel(hole, 24, 24), EMPTY);
    let half = r#"<path fill="rgba(255,0,0,0.5)" d="M0 0h48v48H0z"/>"#;
    assert_eq!(pixel(half, 24, 24), [255, 0, 0, 128]);
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct HeldAsked {
    #[serde(rename = "ID")]
    id: String,
    slug: String,
    title: String,
    #[serde(default)]
    handoff: String,
    #[serde(default)]
    ready: usize,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct PrimingAsked {
    member: String,
    name: String,
    home_dir: String,
    charter_path: String,
    #[serde(rename = "CWD")]
    cwd: String,
    awareness_dirs: Option<Vec<String>>,
    chief: bool,
    notebook_root: String,
    previous_chief: String,
    onboarding: String,
    agent_tools: bool,
    charter: String,
    handoff: String,
    handoff_name: String,
    older_handoffs: Option<Vec<String>>,
    garden_read: bool,
    held: Option<Vec<HeldAsked>>,
    held_total: usize,
    plots: Option<Vec<HeldAsked>>,
}

fn priming(asked: PrimingAsked) -> Priming {
    let held = asked.held.unwrap_or_default().into_iter();
    let plots = asked.plots.unwrap_or_default().into_iter();
    Priming {
        member: asked.member,
        name: asked.name,
        home_dir: asked.home_dir,
        charter_path: asked.charter_path,
        cwd: asked.cwd,
        awareness_dirs: asked.awareness_dirs.unwrap_or_default(),
        chief: asked.chief,
        notebook_root: asked.notebook_root,
        previous_chief: asked.previous_chief,
        onboarding: attn_protocol::OnboardingPath::from_wire(asked.onboarding),
        agent_tools: asked.agent_tools,
        charter: asked.charter,
        handoff: match &asked.handoff[..] {
            "long" => "日".repeat(30000),
            _ => asked.handoff,
        },
        handoff_name: asked.handoff_name,
        older_handoffs: asked.older_handoffs.unwrap_or_default(),
        garden_read: asked.garden_read,
        held: held
            .map(|seed| HeldSeed {
                id: seed.id,
                slug: seed.slug,
                title: seed.title,
                handoff: seed.handoff,
            })
            .collect(),
        held_total: asked.held_total,
        plots: plots
            .map(|plot| PlotReady {
                id: plot.id,
                slug: plot.slug,
                title: plot.title,
                ready: plot.ready,
            })
            .collect(),
    }
}

fn mode(permissions: u32) -> String {
    let letters = "rwxrwxrwx".chars().enumerate();
    let shown = letters.map(|(at, letter)| {
        if permissions >> (8 - at) & 1 == 1 {
            letter
        } else {
            '-'
        }
    });
    std::iter::once('-').chain(shown).collect()
}

fn filed(question: &str) -> String {
    let (session, note) = two(question);
    let home = tempfile::tempdir().unwrap();
    let home = home.path().to_str().unwrap();
    let filed = here(|fs| file_handoff(fs, home, "trellis", note, seeds::now(), session));
    let path = match filed {
        Ok(path) => path,
        Err(err) => return err.replace(home, "HOME"),
    };
    let (dir, name) = path.rsplit_once('/').unwrap();
    let mut told = name[.."2026-12-24T09-30Z-trellis_15.250000000-".len()].to_string() + "\n";
    for entry in here(|fs| fs.read_dir(dir)).unwrap() {
        let shown = entry.file_name().to_str().unwrap().replace(name, "LETTER");
        let mode = mode(entry.metadata().unwrap().permissions().mode());
        let raw = here(|fs| fs.read_to_string(entry.path())).unwrap();
        writeln!(told, "{shown} {mode} {}", quote(&raw)).unwrap();
    }
    told + here(|fs| handoff_session(fs, &path)).unwrap().as_str()
}

#[test]
fn the_crew_answers_as_gos() {
    let mut go = Go::read("crew.");
    go.values.retain(|name, _| !name.starts_with("crew.icon"));
    let taken = |name: &str| ["Trellis", "Trellis-2", &"a".repeat(40), "é"].contains(&name);
    go.agrees("crew.names", |name| {
        [
            verdict(validate_id(name)),
            verdict(validate_name(name)),
            verdict(validate_chief_name(name)),
            quote(&display_name(name)),
            quote(&name_from_key(name)),
            quote(&unused_name(name, taken)),
        ]
        .join("\n")
    });
    let member = |id: &str, name: &str| Member {
        id: id.into(),
        name: name.into(),
        profile_id: "p-1".into(),
        ..Member::default()
    };
    let members = [
        member("trellis", "Trellis"),
        member("keel", "Straße"),
        member("attn-1", ""),
    ];
    go.agrees("crew.resolve", |reference| {
        let found = |member: Option<&Member>| {
            format!(
                "{}{}",
                member.map_or("", |member| &member.id),
                member.is_some()
            )
        };
        found(resolve(reference, &members)) + &found(keyed(reference, &members))
    });
    go.agrees_by(
        "crew.stored_member",
        |raw| {
            let Ok(member) = Member::decode(raw.as_bytes()) else {
                return "error".into();
            };
            let (pending, letter) = (member.pending_onboarding(), member.filed_letter_for("one"));
            [
                told(member.encode()),
                format!(
                    "{} {} {} {} {} {}",
                    quote(
                        pending
                            .as_ref()
                            .map_or("", attn_protocol::OnboardingPath::as_str)
                    ),
                    pending.is_some(),
                    quote(letter.unwrap_or_default()),
                    letter.is_some(),
                    member.filed_letter_for("").is_some(),
                    member.in_data_dir()
                ),
                member.home_dir("/data"),
                member.charter_path("/data/"),
                quote(&member.harness()),
                member.session_kind().as_str().to_owned(),
            ]
            .join("\n")
        },
        but_for_null_lists,
    );
    go.agrees("crew.members_schema", |_| {
        seeds::described(&members_schema())
    });
    go.agrees("crew.priming", |question| {
        let priming = priming(read(question));
        let cut = |text: String| text.replace(&"日".repeat(390), "…");
        format!(
            "{}\n====\n{}\n{}",
            cut(priming.block()),
            cut(priming.garden_section()),
            charter_written(&priming.charter)
        )
    });
    go.agrees("crew.handoff_names", |question| {
        let mut names: Vec<String> = read(question);
        sort_handoff_names(&mut names);
        golang::json(&names).unwrap()
    });
    go.agrees("crew.handoff_note", |note| {
        verdict(validate_handoff_note(note))
    });
    go.agrees("crew.handoff", filed);
    let homes = tempfile::tempdir().unwrap();
    for home in ["trellis", "keel", "Bad", "attn", "empty", "é"] {
        let home = homes.path().join(home);
        here(|fs| fs.create_dir_all(&home, 0o755)).unwrap();
        if !home.ends_with("empty") {
            here(|fs| fs.write(home.join(CHARTER_FILE_NAME), "x", 0o644)).unwrap();
        }
    }
    here(|fs| fs.write(homes.path().join("file"), "", 0o644)).unwrap();
    let homes = homes.path().to_str().unwrap();
    go.agrees("crew.homes", |below| {
        let dir = golang::filepath::join(&[homes, below]);
        let mut said = Vec::new();
        let members = here(|fs| crew::scan_homes(fs, &dir, |warning| said.push(warning)));
        let told = members.map_or_else(
            |err| format!("error: {err}"),
            |members| {
                said.extend(members.into_iter().map(|member| member.id));
                said.join("\n")
            },
        );
        told.replace(homes, "HOMES")
    });
    go.all_asked();
}

#[test]
fn the_named_icons_are_the_ones_the_app_draws() {
    let source = include_str!("../../../../native/crates/attn-ui/src/icon.rs");
    let (_, roles) = source.split_once("pub static ROLES").unwrap();
    let drawn: Vec<&str> = roles
        .split("\"role-")
        .skip(1)
        .filter_map(|rest| rest.split('"').next())
        .collect();
    assert_eq!(drawn, crew::BUILTIN_ICONS);
}

#[test]
fn harness_logos_rasterize_to_monochrome_black_alpha_pngs() {
    let png = rasterize_monochrome_svg(
        24.0,
        r##"<circle cx="8" cy="12" r="5" fill="#ff5500"/><rect x="14" y="8" width="6" height="8" fill="currentColor"/>"##,
        HARNESS_LOGO_PNG_SIDE,
    )
    .expect("colored and currentColor svg");
    let decoded = Pixmap::decode_png(&png).expect("valid png");
    assert_eq!(
        (decoded.width(), decoded.height()),
        (HARNESS_LOGO_PNG_SIDE, HARNESS_LOGO_PNG_SIDE)
    );
    let mut inked = 0usize;
    for px in decoded.data().as_chunks::<4>().0 {
        assert_eq!((px[0], px[1], px[2]), (0, 0, 0));
        if px[3] > 0 {
            inked += 1;
        }
    }
    assert!(inked > 0);

    assert!(rasterize_monochrome_svg(24.0, "   ", 72).is_err());
    assert!(rasterize_monochrome_svg(24.0, "<g/>", 72).is_err());
    assert!(rasterize_monochrome_svg(0.0, "<circle cx='1' cy='1' r='1'/>", 72).is_err());
    assert!(rasterize_monochrome_svg(24.0, "<not-xml", 72).is_err());

    let dir = tempfile::tempdir().unwrap();
    let secret = dir.path().join("secret.svg");
    std::fs::write(
        &secret,
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><rect width="24" height="24" fill="#000"/></svg>"##,
    )
    .unwrap();
    let external = format!(
        r#"<image href="{}" width="24" height="24"/>"#,
        secret.display()
    );
    assert!(rasterize_monochrome_svg(24.0, &external, 72).is_err());
}
