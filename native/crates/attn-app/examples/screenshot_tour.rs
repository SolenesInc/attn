#![expect(clippy::unwrap_used, reason = "screenshot tour example")]

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::LazyLock;

use attn_app::browser::{self, PageId};
use attn_app::desktop::FocusStyle;
use attn_app::screen::Screens;
use attn_app::{Action, Binding, Keymap};
use attn_protocol::{
    ActorView, AgentCatalogResult, AgentCatalogResultMessage, Ask, AskChoice, AskPart, AskQuestion,
    AskReference, AutomationDefinitionResultMessage, AutomationDefinitionSummary,
    AutomationDefinitionsResultMessage, AutomationProvenance, AutomationRunSummary,
    AutomationRunsResultMessage, AutomationSchedulePreviewResultMessage, AutomationState,
    AutomationStateRun, AutomationStatesMessage, Bot, BotExchange, BotExchangeMessage,
    BotExchangesMessage, BotFact, BotFactVersion, BotMemoryMessage, BotQuote, BotSkillChange,
    BotSkillChangeMessage, BotSkillFile, BotSkillFileChange, BotSkillShown, BotSkillsMessage,
    BotVersionsMessage, BrowseDirectoryResultMessage, BusConsumerStatus, BusStatusResultMessage,
    CalloutShowRequestMessage, CalloutStep, CrewCharterDocument, CrewCharterGetResultMessage,
    CrewHandoffsGetResultMessage, CrewMember, DelegationChoice, DelegationFallback,
    DelegationPreferences, DelegationPreferencesResultMessage, DelegationRole, DelegationSelection,
    Desktop, DesktopPane, DesktopTileContentMessage, DirectoryEntry, DraftSaveResultMessage,
    FileActivity, FsIndexResultMessage, GardenBed, GardenPlotReadMessage, GardenSearchHit,
    GardenSearchRange, GardenSearchResultMessage, GetCommandUsageResultMessage,
    GetRepoInfoResultMessage, Harness, HarnessModel, HarnessModelsResultMessage,
    InitialStateMessage, InstallCodexUpdateResultMessage, LaunchDesktopResultMessage,
    LaunchDesktopSetting, LaunchStep, MachineAgents, MachineCapacity, MachineDisk, MachineReading,
    MachineVitals, MachinesReadResultMessage, ModuleAsk, ModuleItemList, ModulePersonCommand,
    ModuleScreen, ModuleSourceEvent, Notification, NotificationListResultMessage, OutpostInfo,
    OutpostUpdate, PR, PartyView, PhoneLink, PhonesUpdatedMessage, Profile, ProfileID,
    RecentFilesResultMessage, RecentLocation, RecentLocationsResultMessage,
    RecordCommandUsageResultMessage, RepoInfo, RepositoriesReadResultMessage, Repository,
    RepositoryCheckout, RepositoryPlace, ResolveSessionsResultMessage, ResolvedSession,
    ReviewBundle, ReviewFile, ReviewFlow, ReviewFlowGroup, ReviewFlowMessage,
    ReviewFlowParticipant, ReviewNotShown, ReviewNote, ReviewRow, ReviewStop, Seed, SeedAnswer,
    SeedCheck, SeedContinuation, SeedDocument, SeedDocumentGetResultMessage, SeedEdge, SeedNote,
    SeedPlotProgress, SeedResult, Session, SessionLaunch, SessionLedgerEntry, SessionListResult,
    SessionListResultMessage, SessionMessage, SessionMessagesGetResultMessage, SessionPullRequest,
    SessionReopen, SessionReopenResultMessage, SessionUsage, SessionUsageModel,
    SettingsUpdatedMessage, SharedCodexBlocker, SharedCodexState, TerminalBinding,
    UpdateChangedMessage, UpdateOutpostProgress, UpdateRun, Worktree, WorktreeListResult,
    WorktreeListResultEvent,
};
use attn_term::{FONT_SIZE, Metrics};
use attn_testkit::tree::{below, pane, row};
use attn_testkit::{Daemon, Request, Target, World, key_event, message};
use image::RgbImage;
use rune::render::{Gpu, OFFSCREEN_FORMAT, Offscreen, Renderer, write_png};
use rune::{Compositor, Frame, Runtime};
use rune::{Key, KeyEvent, Mods};
use serde_json::{Value, json};

const PROFILE: &str = "work";
const DESKTOP: &str = "work/desktop_1";
const SIZE: (f32, f32) = (1440.0, 900.0);

#[derive(Clone, Copy)]
struct Mode {
    window: (f32, f32),
    text: f32,
    long: bool,
}

const TOUR: Mode = Mode {
    window: SIZE,
    text: 1.0,
    long: false,
};

thread_local! {
    static MODE: std::cell::Cell<Mode> = const { std::cell::Cell::new(TOUR) };
    static SCENES: std::cell::RefCell<Vec<String>> = std::cell::RefCell::default();
    static FAILED: std::cell::RefCell<Vec<String>> = std::cell::RefCell::default();
}

fn mode() -> Mode {
    MODE.get()
}

fn window() -> (f32, f32) {
    mode().window
}

fn scripted() -> Daemon {
    let run = mode();
    if run.text == 1.0 && !run.long {
        return Daemon::scripted();
    }
    Daemon::scripted().rewriting(move |message| {
        if run.long {
            lengthen(message);
        }
        if run.text != 1.0 && message["event"] == "initial_state" {
            message["settings"]["uiScale"] = json!(run.text.to_string());
        }
    })
}

/// What a long run adds to a name, a branch, a machine or a folder: a worktree's basename, in
/// Latin and in CJK.
const LONG_NAME: &str =
    "build-and-release-platform-本番の権限を移行する作業ツリー-tokyo-region-primary";

/// What a long run adds to an error: a daemon's failure as it reads.
const LONG_ERROR: &str = "the app server exited with status 1 before it answered its first \
     request, after loading a configuration it could not read from \
     ~/.config/attn/outposts/build-and-release-platform-tokyo-region-primary.toml";

fn lengthen(value: &mut Value) {
    match value {
        Value::Object(fields) => {
            for (key, field) in fields.iter_mut() {
                let Value::String(said) = &mut *field else {
                    lengthen(field);
                    continue;
                };
                if said.is_empty() || said.ends_with(LONG_NAME) || said.ends_with(LONG_ERROR) {
                    continue;
                }
                match key.as_str() {
                    "label" | "name" | "title" | "display_name" | "profile_name"
                    | "desktop_name" | "definition_name" | "subject" | "destination"
                    | "host_name" | "branch" | "current_branch" | "default_branch" => {
                        *said = format!("{said}-{LONG_NAME}");
                    }
                    "path" | "cwd" | "repo" | "main_repo" | "repo_root" | "worktree_path"
                        if said.starts_with('/')
                            && said
                                .rsplit('/')
                                .next()
                                .is_some_and(|last| !last.is_empty() && !last.contains('.')) =>
                    {
                        *said = format!("{said}-{LONG_NAME}");
                    }
                    "error" | "error_message" | "message" | "detail" => {
                        *said = format!("{said}: {LONG_ERROR}");
                    }
                    _ => {}
                }
            }
        }
        Value::Array(items) => items.iter_mut().for_each(lengthen),
        _ => {}
    }
}

fn scene(name: &str, run: impl FnOnce()) {
    let chosen = |scenes: &Vec<String>| {
        scenes.is_empty() || scenes.iter().any(|pattern| glob(pattern, name))
    };
    if !SCENES.with_borrow(chosen) {
        return;
    }
    let run = std::panic::AssertUnwindSafe(run);
    if mode().window == SIZE && mode().text == 1.0 && !mode().long {
        run.0();
        return;
    }
    if std::panic::catch_unwind(run).is_err() {
        FAILED.with_borrow_mut(|failed| failed.push(name.to_owned()));
        SCENE.with_borrow_mut(String::clear);
    }
}

const STATES: [&str; 8] = [
    "working",
    "waiting_input",
    "pending_approval",
    "scheduled",
    "idle",
    "recoverable",
    "unknown",
    "working",
];

const NOTES: &str = r#"# Release notes

A short document that exercises every block the reader draws.

## Highlights

- **Bold**, *italic*, `inline code` and a [link](https://example.com).
- A nested list:
  - second level
  - with ~~strikethrough~~
- [x] A finished task
- [ ] An open task

> A blockquote that runs long enough to wrap onto a second line when the tile
> is narrow, so the bar and the indent show.

### Code

```rust
fn main() {
    let total: u32 = (1..=10).sum();
    println!("total = {total}");
}
```

### Table

| Surface | State | Owner |
| --- | --- | --- |
| Sidebar | done | reviewer |
| Garden | in progress | builder |

1. First numbered item
2. Second numbered item

---

Final paragraph with a seed id s-abc123 and a path `docs/plan.md`.
"#;

const DOCUMENT: &str = "# The plan

Colors move into **one module**, and every view reads them from there.

> A quote, with `inline code` and a [link](https://example.com).

```rust
pub fn scheme_for(setting: Option<&str>) -> &'static ColorScheme {
    let id = setting.unwrap_or(\"attn\");
    SCHEMES.iter().find(|s| s.id == id).copied().unwrap_or(&ATTN) // fallback
}
```

| Token | Means |
| --- | --- |
| accent | what you act on |
| error | what failed |

```mermaid
flowchart LR
  T[theme] --> A[appearance]
  S[color scheme] --> C[colors]
  A --> C
  C --> U[views]
  C --> M[terminal]
```
";

const REVIEW: &str = "---
attn: review
frame: brief
repository: /repo
base: 4139a109c
head: 12e1c7870
---

# Name the sum

The total was computed inline. It now comes from `sum_to`, so the limit has a name.

> [!IMPORTANT]
> One line changes behavior: `main` calls `sum_to(10)`.

For example, `sum_to(3)` returns 6.

## main asks the helper

### totals.rs:1-5

- L3!: The inline range is gone.

## The helper owns the range

### totals.rs:7-9

- L8: Same range, with the limit as a parameter.

## Not shown

- README.md: wording only
";

fn settings(dark: bool) -> Option<BTreeMap<String, String>> {
    let theme = if dark { "dark" } else { "light" };
    let mut settings = BTreeMap::from([("theme".to_owned(), theme.to_owned())]);
    if let Some(scheme) = SCHEME.with_borrow(Clone::clone) {
        settings.insert("color_scheme".to_owned(), scheme);
    }
    Some(settings)
}

fn profile() -> Profile {
    Profile {
        id: ProfileID::new(PROFILE),
        name: "Work".into(),
        current_desktop_id: DESKTOP.into(),
        ..Profile::default()
    }
}

fn session(id: &str, state: &str) -> Session {
    Session {
        id: attn_protocol::SessionID::new(id),
        label: format!("{state} agent"),
        agent: "claude".into(),
        state: attn_protocol::SessionState::from_wire(state),
        directory: "/repo".into(),
        profile_id: ProfileID::new(PROFILE),
        ..Session::default()
    }
}

fn agent_pane(desktop: &str, pane: &str, session: &str) -> DesktopPane {
    DesktopPane {
        desktop_id: desktop.into(),
        pane_id: pane.into(),
        runtime_id: attn_protocol::TerminalID::new(format!("r-{pane}")),
        session_id: attn_protocol::SessionID::new(session),
        title: format!("Agent {pane}"),
        kind: attn_protocol::LayoutPaneKind::Agent,
    }
}

fn desktop(id: &str, order: &str, tree: Value, panes: Vec<DesktopPane>) -> Desktop {
    Desktop {
        id: id.into(),
        profile_id: ProfileID::new(PROFILE),
        name: format!("Desktop {order}"),
        order_key: order.into(),
        tree_json: tree.to_string(),
        active_pane_id: panes.first().map(|p| p.pane_id.clone()).unwrap_or_default(),
        panes,
        revision: 1,
        ..Desktop::default()
    }
}

fn document_tile(id: &str, path: &str) -> Value {
    json!({
        "type": "tile",
        "tile_id": id,
        "tile_kind": "markdown",
        "tile_params": json!({ "path": path }).to_string(),
    })
}

fn initial(dark: bool, tile: Value, seeds: Vec<Seed>) -> InitialStateMessage {
    let sessions: Vec<Session> = STATES
        .iter()
        .enumerate()
        .map(|(n, state)| session(&format!("s{n}"), state))
        .collect();
    let mut sessions = sessions;
    sessions[1].priority = Some(true);
    sessions[2].dispatcher_session_id = Some(attn_protocol::SessionID::new("s1"));
    sessions[2].delegated_from_chief = Some(true);
    sessions[2].delegation_role = Some(attn_protocol::SessionDelegationRole {
        name: "Builder".into(),
        icon: Some("code".into()),
        ..Default::default()
    });
    sessions[3].host = Some("studio".into());
    let mut desktops = vec![desktop(
        DESKTOP,
        "1",
        row(vec![pane("a"), tile]),
        vec![agent_pane(DESKTOP, "a", "s0")],
    )];
    for n in 1..STATES.len() {
        let id = format!("work/desktop_{}", n + 1);
        let pane_id = format!("p{n}");
        desktops.push(desktop(
            &id,
            &(n + 1).to_string(),
            pane(&pane_id),
            vec![agent_pane(&id, &pane_id, &format!("s{n}"))],
        ));
    }
    InitialStateMessage {
        selected_profile_id: Some(ProfileID::new(PROFILE)),
        profiles: Some(vec![profile()]),
        sessions: Some(sessions),
        desktops: Some(desktops),
        settings: settings(dark),
        seeds_total: Some(seeds.len() as i64),
        seeds: Some(seeds),
        daemon_instance_id: Some("daemon-1".into()),
        ..InitialStateMessage::new()
    }
}

fn start(daemon: Daemon) -> World {
    let mut world = World::start_sized(daemon, window());
    world.open_desktop();
    world
}

fn deliver(world: &mut World, path: &str, content: &str, review: Option<ReviewBundle>) {
    deliver_to(world, "m", path, content, review);
}

fn deliver_to(
    world: &mut World,
    tile: &str,
    path: &str,
    content: &str,
    review: Option<ReviewBundle>,
) {
    world.daemon.emit(DesktopTileContentMessage {
        desktop_id: DESKTOP.into(),
        tile_id: tile.into(),
        tile_kind: "markdown".into(),
        path: path.into(),
        content: content.into(),
        review,
        ..DesktopTileContentMessage::new()
    });
    world.settle();
}

fn print_colors(world: &mut World) {
    let mut text = String::from("\x1b[H\x1b[2J$ attn colors\r\n");
    for base in [40, 100] {
        for n in 0..8 {
            text.push_str(&format!("\x1b[{}m {:>3} \x1b[0m", base + n, base + n));
        }
        text.push_str("\r\n");
    }
    for base in [30, 90] {
        for n in 0..8 {
            text.push_str(&format!("\x1b[{}m {:>3} \x1b[0m", base + n, base + n));
        }
        text.push_str("\r\n");
    }
    text.push_str("\x1b[1mbold\x1b[0m \x1b[2mdim\x1b[0m \x1b[4munderline\x1b[0m \x1b[7minverse\x1b[0m plain\r\n");
    text.push_str("a line to select across the terminal\r\n$ ");
    write(world, &text);
}

fn write(world: &mut World, text: &str) {
    write_to(world, "r-a", text);
}

fn write_to(world: &mut World, runtime: &str, text: &str) {
    let id = runtime.as_bytes();
    let mut frame = vec![0x01, id.len() as u8];
    frame.extend_from_slice(id);
    frame.extend_from_slice(&1u32.to_be_bytes());
    frame.extend_from_slice(text.as_bytes());
    world.daemon.emit_frame(frame);
    world.settle();
}

fn cell(world: &World, col: u16, row: u16) -> (f32, f32) {
    let (rect, _) = world
        .runtime()
        .presented("terminal.r-a")
        .expect("terminal a is drawn");
    let metrics = Metrics::of(FONT_SIZE);
    (
        rect[0] + (f32::from(col) + 0.5) * metrics.cell_w,
        rect[1] + (f32::from(row) + 0.5) * metrics.cell_h,
    )
}

fn select(world: &mut World) {
    let (from, to) = (cell(world, 2, 6), cell(world, 20, 6));
    world.gesture(|app| {
        app.runtime.pointer_down(from.0, from.1);
        app.runtime.pointer_move(to.0, to.1);
        app.runtime.pointer_up(to.0, to.1);
        app.runtime.pointer_leave();
    });
}

fn press(world: &mut World, action: Action) {
    let chord = match Keymap::from_setting(None, attn_testkit::platform()).binding(&action) {
        Some(Binding::Chord(chord)) => key_event(&chord),
        other => panic!("{} has no single chord: {other:?}", action.id()),
    };
    world.gesture(|app| app.key(chord));
}

fn run(world: &mut World, action: Action) {
    world.gesture(|app| {
        app.update(|state, tx| {
            attn_app::dispatch(state, action, tx);
        })
    });
}

fn seed(id: &str, title: &str, status: &str, parent: Option<&str>) -> Seed {
    Seed {
        profile_id: ProfileID::new(PROFILE),
        id: id.into(),
        title: title.into(),
        status: status.into(),
        planter: ActorView {
            name: "the user".into(),
            r#ref: attn_protocol::ActorRef::new("user"),
        },
        created_at: "2026-11-13T09:00:00Z".into(),
        updated_at: "2026-11-13T09:00:00Z".into(),
        rev: 1,
        edges: parent
            .map(|p| SeedEdge {
                kind: "part-of".into(),
                to: p.into(),
            })
            .into_iter()
            .collect(),
        ..Seed::default()
    }
}

fn seeds() -> Vec<Seed> {
    vec![
        Seed {
            plot_progress: Some(SeedPlotProgress {
                total: 3,
                ready: 1,
                ..SeedPlotProgress::default()
            }),
            body: "Three steps, in order. Each lands on its own.\n\n\
                   - D2. The waiting mark is orange in both themes.\n\
                   - F1. Rows read their state from a dot.\n"
                .into(),
            ..seed("s-plot", "Catppuccin for attn", "growing", None)
        },
        Seed {
            body: "Every view reads its colors from one module.".into(),
            ..seed("s-one", "Colors in one place", "growing", Some("s-plot"))
        },
        seed(
            "s-two",
            "Catppuccin color schemes",
            "planted",
            Some("s-plot"),
        ),
        seed("s-three", "A harvested seed", "harvested", Some("s-plot")),
        seed("s-loose", "A loose seed", "planted", None),
        seed("s-wither", "A withered seed", "withered", None),
    ]
}

fn review_line(kind: &str, old: Option<i64>, now: Option<i64>, text: &str) -> ReviewRow {
    ReviewRow {
        kind: kind.into(),
        old,
        now,
        text: text.into(),
        ..ReviewRow::default()
    }
}

fn review_note(line: i64, at: i64, look: bool, text: &str) -> ReviewNote {
    ReviewNote {
        line,
        from: at,
        to: at,
        now_from: at,
        now_to: at,
        look,
        text: text.into(),
    }
}

fn review() -> ReviewBundle {
    let stop = |heading_line: i64, (now_from, now_to): (i64, i64), rows, notes| ReviewStop {
        heading_line,
        path: "totals.rs".into(),
        from: now_from,
        to: now_to,
        now_from,
        now_to,
        file_hash: "h1".into(),
        rows,
        notes,
        ..ReviewStop::default()
    };
    let file = |path: &str, added, removed| ReviewFile {
        path: path.into(),
        status: "modified".into(),
        added,
        removed,
        ..ReviewFile::default()
    };
    ReviewBundle {
        frame: "brief".into(),
        repository: "/repo".into(),
        base: Some("4139a109c".into()),
        head: "12e1c7870".into(),
        stops: vec![
            stop(
                20,
                (1, 5),
                vec![
                    review_line("-", Some(1), None, "/// Sums the numbers from one to ten."),
                    review_line(
                        "+",
                        None,
                        Some(1),
                        "/// Sums the numbers from one to a limit.",
                    ),
                    review_line(" ", Some(2), Some(2), "fn main() {"),
                    review_line("-", Some(3), None, "    let total: u32 = (1..=10).sum();"),
                    review_line("+", None, Some(3), "    let total = sum_to(10);"),
                    review_line(" ", Some(4), Some(4), "    println!(\"total = {total}\");"),
                    review_line("+", None, Some(5), "}"),
                ],
                vec![review_note(22, 3, true, "The inline range is gone.")],
            ),
            stop(
                26,
                (7, 9),
                vec![
                    review_line("+", None, Some(7), "fn sum_to(limit: u32) -> u32 {"),
                    review_line("+", None, Some(8), "    (1..=limit).sum()"),
                    review_line(" ", Some(5), Some(9), "}"),
                ],
                vec![review_note(
                    28,
                    8,
                    false,
                    "Same range, with the limit as a parameter.",
                )],
            ),
        ],
        files: vec![file("totals.rs", 6, 2), file("README.md", 1, 1)],
        not_shown: vec![ReviewNotShown {
            path: "README.md".into(),
            reason: "wording only".into(),
            line: 32,
        }],
        ..ReviewBundle::default()
    }
}

fn serve_totals(daemon: &Daemon) {
    daemon.on("review_file", |r: &Request| {
        let rows = vec![
            review_line("-", Some(1), None, "/// Sums the numbers from one to ten."),
            review_line(
                "+",
                None,
                Some(1),
                "/// Sums the numbers from one to a limit.",
            ),
            review_line(" ", Some(2), Some(2), "fn main() {"),
            review_line("-", Some(3), None, "    let total: u32 = (1..=10).sum();"),
            review_line("+", None, Some(3), "    let total = sum_to(10);"),
            review_line(" ", Some(4), Some(4), "    println!(\"total = {total}\");"),
            review_line("+", None, Some(5), "}"),
            review_line("+", None, Some(6), ""),
            review_line("+", None, Some(7), "fn sum_to(limit: u32) -> u32 {"),
            review_line("+", None, Some(8), "    (1..=limit).sum()"),
            review_line(" ", Some(5), Some(9), "}"),
            review_line(" ", Some(6), Some(10), ""),
            review_line(" ", Some(7), Some(11), "fn label(n: u32) -> String {"),
            review_line(" ", Some(8), Some(12), "    format!(\"item {n}\")"),
            review_line(" ", Some(9), Some(13), "}"),
        ];
        json!({"event": "review_file_result", "success": true, "path": r["path"],
            "rows": rows, "hash": "h1"})
    });
}

fn pixels<S: 'static>(
    rt: &mut Runtime<S>,
    compositor: &mut impl Compositor<S>,
) -> (u32, u32, Vec<u8>) {
    draw(&GPU, rt, compositor)
}

fn draw<S: 'static>(
    gpu: &Gpu,
    rt: &mut Runtime<S>,
    compositor: &mut impl Compositor<S>,
) -> (u32, u32, Vec<u8>) {
    let (w, h) = rt.window_viewport();
    let scale = rt.window_scale();
    let size = ((w * scale).round() as u32, (h * scale).round() as u32);
    let format = if rt.srgb_blend() {
        OFFSCREEN_FORMAT.remove_srgb_suffix()
    } else {
        OFFSCREEN_FORMAT
    };
    let mut renderer = Renderer::new(&gpu.device, format);
    renderer.set_srgb_blend(rt.srgb_blend());
    renderer.set_retain_cpu_for_handover(true);
    renderer.attach_text(&mut rt.text.atlas);
    rt.text.atlas.invalidate();
    let target = Offscreen::with_format(&gpu.device, size.0, size.1, format);
    renderer.upload_images(&gpu.device, &gpu.queue, &mut rt.images);
    renderer.prepare_surfaces(&gpu.device, &gpu.queue, &rt.surfaces, size);
    renderer.set_element_shaders(rt.element_shaders());
    renderer.set_layer_masks(rt.layer_masks());
    renderer.set_layer_motion_blurs(rt.layer_motion_blurs());
    renderer.set_layer_scroll_fade_blurs(rt.layer_scroll_fade_blurs());
    renderer.set_layer_drop_shadows(rt.layer_drop_shadows());
    renderer.set_backdrop_filters(rt.backdrop_filters());
    renderer.set_presence_blur_cohort(rt.presence_blur_cohort());
    let mut encoder = gpu.device.create_command_encoder(&Default::default());
    compositor.render(&mut Frame {
        device: &gpu.device,
        queue: &gpu.queue,
        encoder: &mut encoder,
        target: &target.view,
        format,
        size,
        dt: 0.0,
        update_ms: 0.0,
        rt,
        ui: &mut renderer,
    });
    target.copy(&mut encoder);
    renderer.submit(&gpu.queue, encoder);
    (size.0, size.1, target.read(&gpu.device))
}

static GPU: LazyLock<Gpu> = LazyLock::new(|| {
    Gpu::try_with_features(
        Gpu::instance(),
        None,
        Compositor::<attn_app::State>::features(&Screens::default()),
    )
    .unwrap_or_else(|error| panic!("{error}"))
});

thread_local! {
    static OUT: std::cell::RefCell<PathBuf> = std::cell::RefCell::default();
    static SCHEME: std::cell::RefCell<Option<String>> = std::cell::RefCell::default();
    static ONLY: std::cell::RefCell<Vec<(String, bool)>> = std::cell::RefCell::default();
    static SCENE: std::cell::RefCell<String> = std::cell::RefCell::default();
}

fn drawing(name: &str) -> bool {
    let chosen = ONLY.with_borrow_mut(|only| {
        let mut chosen = only.is_empty();
        for (pattern, matched) in only.iter_mut() {
            if glob(pattern, name) {
                *matched = true;
                chosen = true;
            }
        }
        chosen
    });
    if chosen {
        SCENE.set(name.to_owned());
    }
    chosen
}

fn glob(pattern: &str, name: &str) -> bool {
    let mut parts = pattern.split('*');
    let Some(mut rest) = name.strip_prefix(parts.next().unwrap_or_default()) else {
        return false;
    };
    let parts: Vec<&str> = parts.collect();
    let Some((last, middle)) = parts.split_last() else {
        return rest.is_empty();
    };
    for part in middle {
        let Some(at) = rest.find(part) else {
            return false;
        };
        rest = &rest[at + part.len()..];
    }
    rest.ends_with(last)
}

fn save(name: &str, dark: bool, (w, h, rgba): (u32, u32, Vec<u8>)) {
    let appearance = if dark { "dark" } else { "light" };
    let path = OUT.with_borrow(|out| out.join(format!("{name}-{appearance}.png")));
    write_png(&path, w, h, &rgba).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    SCENE.with_borrow_mut(String::clear);
}

fn snap(world: &mut World, name: &str, dark: bool) {
    if !drawing(name) {
        return;
    }
    let mut shot = None;
    let mut cost = None;
    let tree: Value =
        serde_json::from_str(&world.screen().to_string()).unwrap_or_else(|e| panic!("{name}: {e}"));
    let sideways = sideways_views(&tree);
    let mut cut = Vec::new();
    let mut overprinted = Vec::new();
    let mut reach = None;
    world.gesture(|app| {
        shot = Some(pixels(app.runtime, &mut Screens::default()));
        let elements = app.runtime.elements();
        cost = Some((elements.len(), app.runtime.instances.len()));
        cut = cut_text(&elements, &sideways);
        overprinted = overprinted_text(&elements);
        reach = Some(reach_of(&elements));
    });
    save(name, dark, shot.expect("the window drew"));
    if let Some((nodes, instances)) = cost {
        record_cost(name, dark, nodes, instances);
    }
    record_cuts(name, dark, &cut);
    record_overprints(name, dark, &overprinted);
    if dark && let Some(reach) = reach {
        record_reach(name, &reach);
        record_a11y(name, &world.screen().to_string());
    }
}

fn record_a11y(name: &str, tree: &str) {
    let tree: Value = serde_json::from_str(tree).unwrap_or_else(|e| panic!("{name}: {e}"));
    let mut lines = Vec::new();
    let mut stack = vec![(&tree, "-".to_owned(), "-".to_owned())];
    while let Some((node, keyed, named)) = stack.pop() {
        let field = |f: &str| {
            node.get(f)
                .map(|v| v.as_str().map_or_else(|| v.to_string(), str::to_owned))
                .unwrap_or_else(|| "-".to_owned())
                .replace(['\n', '\t'], " ")
        };
        if node.get("key").is_some() {
            let mut line = [
                "key",
                "role",
                "name",
                "value",
                "description",
                "states",
                "level",
                "actions",
            ]
            .map(field)
            .to_vec();
            line.push(keyed.clone());
            line.push(named.clone());
            lines.push(line.join("\t"));
        }
        let keyed = node
            .get("key")
            .and_then(Value::as_str)
            .map_or(keyed, str::to_owned);
        let named = node.get("name").and_then(Value::as_str).map_or(named, |n| {
            format!("{} {}", field("role"), n.replace(['\n', '\t'], " "))
        });
        if let Some(children) = node.get("children").and_then(Value::as_array) {
            stack.extend(
                children
                    .iter()
                    .rev()
                    .map(|child| (child, keyed.clone(), named.clone())),
            );
        }
    }
    lines.sort();
    let dir = OUT.with_borrow(|out| out.join("a11y"));
    std::fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display()));
    let path = dir.join(format!("{name}.tsv"));
    std::fs::write(&path, lines.join("\n") + "\n")
        .unwrap_or_else(|e| panic!("{}: {e}", path.display()));
}

fn in_field(elements: &[rune::ElementInfo], mut at: usize) -> bool {
    loop {
        if matches!(elements[at].role, "textbox" | "searchbox") {
            return true;
        }
        match elements[at].parent {
            Some(parent) => at = parent,
            None => return false,
        }
    }
}

fn cut_text(elements: &[rune::ElementInfo], sideways: &[(String, [f32; 4])]) -> Vec<(String, f32)> {
    let is_sideways = |e: &rune::ElementInfo| {
        let near = |a: [f32; 4], b: [f32; 4]| (0..4).all(|i| (a[i] - b[i]).abs() < 0.5);
        sideways.iter().any(|(key, bounds)| {
            e.key.as_deref() == Some(key.as_str())
                && (near(e.rect, *bounds) || near(e.visible, *bounds))
        })
    };
    let scrolls_sideways = |mut at: usize| {
        while let Some(parent) = elements[at].parent {
            if is_sideways(&elements[parent]) {
                return true;
            }
            at = parent;
        }
        false
    };
    elements
        .iter()
        .enumerate()
        .filter(|(_, e)| !e.inert && e.opacity > 0.0)
        .filter_map(|(at, e)| {
            let said = e.text.as_ref()?;
            let [x, _, w, _] = e.rect;
            let [vx, _, vw, vh] = e.visible;
            if said.trim().is_empty() || vw <= 0.0 || vh <= 0.0 {
                return None;
            }
            if scrolls_sideways(at) || in_field(elements, at) {
                return None;
            }
            let [ix, _, iw, _] = e
                .text_size
                .map_or(e.rect, |[w, h]| [e.rect[0], e.rect[1], w, h]);
            let across = |from: f32, to: f32| (ix + iw).min(to) - ix.max(from);
            if across(vx, vx + vw) <= 0.5 {
                return None;
            }
            let hidden = iw - across(vx.max(x), (vx + vw).min(x + w)).max(0.0);
            (hidden > 0.5).then(|| (said.clone(), hidden))
        })
        .collect()
}

fn sideways_views(tree: &Value) -> Vec<(String, [f32; 4])> {
    let mut found = Vec::new();
    let mut stack = vec![tree];
    while let Some(node) = stack.pop() {
        let offers_left = node["actions"]
            .as_array()
            .is_some_and(|actions| actions.iter().any(|a| a == "scroll-left"));
        if let (true, Some(key), Some(bounds)) =
            (offers_left, node["key"].as_str(), node["bounds"].as_array())
        {
            let at = |i: usize| bounds.get(i).and_then(Value::as_f64).unwrap_or_default() as f32;
            found.push((key.to_owned(), [at(0), at(1), at(2), at(3)]));
        }
        if let Some(children) = node["children"].as_array() {
            stack.extend(children);
        }
    }
    found
}

fn record_cuts(name: &str, dark: bool, cut: &[(String, f32)]) {
    use std::io::Write;
    let appearance = if dark { "dark" } else { "light" };
    let path = OUT.with_borrow(|out| out.join("clips.tsv"));
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let screen = format!("{name}-{appearance}");
    let mut lines = vec![format!("{screen}\t{}\t\t", cut.len())];
    lines.extend(cut.iter().map(|(said, hidden)| {
        format!(
            "{screen}\t\t{hidden:.1}\t{}",
            said.replace(['\t', '\n'], " ")
        )
    }));
    for line in lines {
        writeln!(file, "{line}").unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    }
}

fn overprinted_text(elements: &[rune::ElementInfo]) -> Vec<(String, String)> {
    let holders = |mut at: usize| {
        let mut up = vec![at];
        while let Some(parent) = elements[at].parent {
            up.push(parent);
            at = parent;
        }
        up
    };
    let hides = |e: &rune::ElementInfo, [x, y, w, h]: [f32; 4]| {
        let [vx, vy, vw, vh] = e.visible;
        (e.fill.a > 0.99 || e.backdrop_blur > 0.0)
            && vx <= x + 0.5
            && vy <= y + 0.5
            && vx + vw + 0.5 >= x + w
            && vy + vh + 0.5 >= y + h
    };
    let texts: Vec<usize> = elements
        .iter()
        .enumerate()
        .filter(|(_, e)| !e.exiting && e.opacity > 0.0 && e.visible[2] > 0.0 && e.visible[3] > 0.0)
        .filter(|(_, e)| e.text.as_ref().is_some_and(|t| !t.trim().is_empty()))
        .filter(|(at, e)| {
            !e.path.contains("#link-") && !e.path.contains("#mark-") && !in_field(elements, *at)
        })
        .map(|(at, _)| at)
        .collect();
    let mut pairs = Vec::new();
    for (n, &a) in texts.iter().enumerate() {
        let under = holders(a);
        for &b in &texts[n + 1..] {
            let ([ax, ay, aw, ah], [bx, by, bw, bh]) = (elements[a].visible, elements[b].visible);
            let (x, y) = (ax.max(bx), ay.max(by));
            let crossed = [x, y, (ax + aw).min(bx + bw) - x, (ay + ah).min(by + bh) - y];
            if crossed[2] <= 0.5 || crossed[3] <= 0.5 || under.contains(&b) {
                continue;
            }
            let over = holders(b);
            if over.contains(&a) {
                continue;
            }
            let covered = over
                .iter()
                .filter(|at| !under.contains(at))
                .any(|&at| hides(&elements[at], crossed));
            if !covered {
                let said = |at: usize| elements[at].text.clone().unwrap_or_default();
                pairs.push((said(a), said(b)));
            }
        }
    }
    pairs
}

fn record_overprints(name: &str, dark: bool, pairs: &[(String, String)]) {
    use std::io::Write;
    let appearance = if dark { "dark" } else { "light" };
    let path = OUT.with_borrow(|out| out.join("overlaps.tsv"));
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let screen = format!("{name}-{appearance}");
    let flat = |said: &str| said.replace(['\t', '\n'], " ");
    let mut lines = vec![format!("{screen}\t{}\t\t", pairs.len())];
    lines.extend(
        pairs
            .iter()
            .map(|(a, b)| format!("{screen}\t\t{}\t{}", flat(a), flat(b))),
    );
    for line in lines {
        writeln!(file, "{line}").unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    }
}

fn reach_of(elements: &[rune::ElementInfo]) -> String {
    let line = |e: &rune::ElementInfo| {
        format!(
            "{}\t{}\t{}\n",
            e.key.as_deref().unwrap_or("-"),
            e.role,
            e.label.as_deref().unwrap_or("-").replace('\n', " ")
        )
    };
    let live = elements.iter().filter(|e| !e.exiting && !e.inert);
    let stops: String = live.clone().filter(|e| e.focusable).map(line).collect();
    let mut keyed: Vec<String> = live
        .filter(|e| !e.focusable && e.key.is_some())
        .map(line)
        .collect();
    keyed.sort();
    format!("# tab stops\n{stops}# keyed\n{}", keyed.concat())
}

fn record_reach(name: &str, reach: &str) {
    let dir = OUT.with_borrow(|out| out.join("reach"));
    std::fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display()));
    let path = dir.join(format!("{name}.tsv"));
    std::fs::write(&path, reach).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
}

fn record_cost(name: &str, dark: bool, nodes: usize, instances: usize) {
    use std::io::Write;
    let appearance = if dark { "dark" } else { "light" };
    let path = OUT.with_borrow(|out| out.join("cost.tsv"));
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    writeln!(file, "{name}-{appearance}\t{nodes}\t{instances}")
        .unwrap_or_else(|e| panic!("{}: {e}", path.display()));
}

struct Interface;

impl<S: 'static> Compositor<S> for Interface {
    fn render(&mut self, f: &mut Frame<'_, S>) {
        let clear = f.rt.clear_color();
        f.prepare_ui();
        f.ui.draw_with(f.encoder, f.target, clear, &mut |_, _| {});
    }
}

fn snap_capture(world: &mut World, name: &str, dark: bool) {
    if !drawing(name) {
        return;
    }
    let mut shot = None;
    world.capture_gesture(|panel| shot = Some(pixels(panel.runtime, &mut Interface)));
    save(name, dark, shot.expect("the capture panel drew"));
}

fn snap_tile_window(world: &mut World, name: &str, dark: bool) {
    if !drawing(name) {
        return;
    }
    let windows = world.tile_windows();
    let key = windows.first().expect("a tile window is open").key.clone();
    let mut shot = None;
    world.tile_gesture(&key, |app| {
        shot = Some(pixels(app.runtime, &mut Screens::default()))
    });
    save(name, dark, shot.expect("the tile window drew"));
}

fn sidebar_and_terminal(dark: bool) {
    let daemon = scripted().state(initial(dark, document_tile("m", "/repo/plan.md"), vec![]));
    let mut world = start(daemon);
    deliver(&mut world, "/repo/plan.md", DOCUMENT, None);
    print_colors(&mut world);
    select(&mut world);
    snap(&mut world, "sidebar-terminal-markdown", dark);
}

fn sidebar_crew_and_empty(dark: bool) {
    let mut state = initial(dark, document_tile("m", "/repo/plan.md"), vec![]);
    let chief_session = Session {
        crew_member: Some("chief".into()),
        chief_of_staff: Some(true),
        label: "Chief".into(),
        ..session("chief-day", "waiting_input")
    };
    state.sessions.get_or_insert_default().push(chief_session);
    let desktops = state.desktops.get_or_insert_default();
    desktops.truncate(3);
    if let Some(first) = desktops.first_mut() {
        first.shortcut_slot = Some(1);
    }
    if let Some(second) = desktops.get_mut(1) {
        second.shortcut_slot = Some(4);
        second.name = "MCP".into();
    }
    if let Some(third) = desktops.get_mut(2) {
        third.shortcut_slot = Some(8);
        third.name = "Agents".into();
    }
    desktops.push(Desktop {
        id: "work/desktop_chief".into(),
        profile_id: ProfileID::new(PROFILE),
        name: "Chief".into(),
        order_key: "85".into(),
        active_pane_id: "p-chief".into(),
        tree_json: pane("p-chief").to_string(),
        panes: vec![agent_pane("work/desktop_chief", "p-chief", "chief-day")],
        ..Desktop::default()
    });
    desktops.push(Desktop {
        id: "work/desktop_6".into(),
        profile_id: ProfileID::new(PROFILE),
        name: "Familiar".into(),
        order_key: "90".into(),
        shortcut_slot: Some(6),
        ..Desktop::default()
    });
    desktops.push(Desktop {
        id: "work/desktop_asst".into(),
        profile_id: ProfileID::new(PROFILE),
        name: "assistant".into(),
        order_key: "95".into(),
        ..Desktop::default()
    });
    let member =
        |id: &str, name: &str, chief: bool, binding: Option<&str>, desktop: Option<&str>| {
            CrewMember {
                id: id.into(),
                name: name.into(),
                chief: Some(chief),
                agent: Some("claude".into()),
                resolved_agent: "claude".into(),
                profile_id: ProfileID::new(PROFILE),
                binding_session: binding.map(attn_protocol::SessionID::new),
                launch_desktop: desktop.map(|d| LaunchDesktopSetting {
                    desktop_id: Some(d.into()),
                    ..LaunchDesktopSetting::default()
                }),
                revision: 1,
                ..CrewMember::default()
            }
        };
    state.crew = Some(vec![
        member(
            "chief",
            "Chief",
            true,
            Some("chief-day"),
            Some("work/desktop_chief"),
        ),
        member("vesta", "Vesta", false, None, None),
        member("tendril", "Tendril", false, None, None),
    ]);
    let mut world = start(scripted().state(state));
    deliver(&mut world, "/repo/plan.md", DOCUMENT, None);
    snap(&mut world, "sidebar-crew-and-empty", dark);
}

fn sidebar_crew_icons(dark: bool) {
    let mut state = initial(dark, document_tile("m", "/repo/plan.md"), vec![]);
    let day = |id: &str, member: &str, chief: bool, state: &str| Session {
        crew_member: Some(member.into()),
        chief_of_staff: chief.then_some(true),
        label: member.into(),
        ..session(id, state)
    };
    state.sessions.get_or_insert_default().extend([
        day("chief-day", "chief", true, "waiting_input"),
        day("fern-day", "fern", false, "working"),
        day("keel-day", "keel", false, "idle"),
    ]);
    let member = |id: &str, name: &str, binding: Option<&str>| CrewMember {
        id: id.into(),
        name: name.into(),
        chief: Some(id == "chief"),
        agent: Some("claude".into()),
        resolved_agent: "claude".into(),
        profile_id: ProfileID::new(PROFILE),
        binding_session: binding.map(attn_protocol::SessionID::new),
        revision: 1,
        ..CrewMember::default()
    };
    state.crew = Some(vec![
        CrewMember {
            icon_svg: Some(
                r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path fill="#6b4fd8" d="M12 1 5 19h14z"/><ellipse cx="12" cy="19.5" rx="11" ry="3" fill="#4a35a8"/><circle cx="11" cy="9" r="1.2" fill="#ffd84a"/></svg>"##
                    .into(),
            ),
            ..member("chief", "Gandalf", Some("chief-day"))
        },
        CrewMember {
            icon: Some("🦉".into()),
            ..member("fern", "Fern", Some("fern-day"))
        },
        member("keel", "Keel", Some("keel-day")),
        CrewMember {
            icon: Some("bug".into()),
            ..member("ash", "Ash", None)
        },
    ]);
    let mut world = start(scripted().state(state));
    deliver(&mut world, "/repo/plan.md", DOCUMENT, None);
    snap(&mut world, "sidebar-crew-icons", dark);
}

fn sidebar_automations(dark: bool) {
    let mut state = initial(dark, document_tile("m", "/repo/plan.md"), vec![]);
    let auto = |id: i64, name: &str, run_id: &str| AutomationProvenance {
        run_id: run_id.into(),
        definition_id: id,
        definition_name: name.into(),
        trigger_type: "scheduled".into(),
        ..AutomationProvenance::default()
    };
    let sessions = state.sessions.get_or_insert_default();
    sessions.push(Session {
        crew_member: Some("chief".into()),
        chief_of_staff: Some(true),
        label: "Chief".into(),
        ..session("chief-day", "waiting_input")
    });
    sessions.push(Session {
        label: "CI sheriff: main CI".into(),
        turn_owed: Some(true),
        turn_opened_at: Some("2026-09-26T09:00:00Z".into()),
        automation: Some(auto(1, "Sheriff", "r-1")),
        ..session("auto-sheriff", "waiting_input")
    });
    sessions.push(Session {
        label: "Feature map audit".into(),
        automation: Some(AutomationProvenance {
            pull_request: Some(attn_protocol::PullRequestProvenance {
                repository: "SolenesInc/attn".into(),
                number: 948,
                url: "https://github.com/SolenesInc/attn/pull/948".into(),
                ..attn_protocol::PullRequestProvenance::default()
            }),
            ..auto(2, "Feature map audit", "r-2")
        }),
        ..session("auto-audit", "working")
    });
    sessions.push(Session {
        label: "Reviewing Recent".into(),
        state_since: "2026-09-26T11:00:00Z".into(),
        automation: Some(auto(3, "Review main", "r-3")),
        ..session("auto-review", "idle")
    });
    sessions.push(Session {
        label: "Sheriff: land drive".into(),
        state_since: "2026-09-26T10:00:00Z".into(),
        automation: Some(auto(4, "docs sheriff", "r-4")),
        ..session("auto-docs", "idle")
    });
    sessions.push(Session {
        label: "Land feature map".into(),
        state_since: "2026-09-26T09:00:00Z".into(),
        automation: Some(auto(5, "land feature map drive", "r-5")),
        ..session("auto-land", "idle")
    });
    let desktops = state.desktops.get_or_insert_default();
    desktops.truncate(2);
    if let Some(first) = desktops.first_mut() {
        first.shortcut_slot = Some(1);
    }
    if let Some(second) = desktops.get_mut(1) {
        second.shortcut_slot = Some(4);
        second.name = "MCP".into();
    }
    desktops.push(Desktop {
        id: "work/desktop_chief".into(),
        profile_id: ProfileID::new(PROFILE),
        name: "Chief".into(),
        order_key: "85".into(),
        active_pane_id: "p-chief".into(),
        tree_json: pane("p-chief").to_string(),
        panes: vec![agent_pane("work/desktop_chief", "p-chief", "chief-day")],
        ..Desktop::default()
    });
    desktops.push(Desktop {
        id: "work/desktop_6".into(),
        profile_id: ProfileID::new(PROFILE),
        name: "Familiar".into(),
        order_key: "90".into(),
        shortcut_slot: Some(6),
        ..Desktop::default()
    });
    for (id, order, name, pid, sid) in [
        ("auto-d1", "91", "Sheriff", "p-a1", "auto-sheriff"),
        ("auto-d2", "92", "Feature map audit", "p-a2", "auto-audit"),
        ("auto-d3", "93", "Review main", "p-a3", "auto-review"),
        ("auto-d4", "94", "docs sheriff", "p-a4", "auto-docs"),
        ("auto-d5", "95", "land drive", "p-a5", "auto-land"),
    ] {
        desktops.push(Desktop {
            id: id.into(),
            profile_id: ProfileID::new(PROFILE),
            name: name.into(),
            order_key: order.into(),
            active_pane_id: pid.into(),
            tree_json: pane(pid).to_string(),
            panes: vec![agent_pane(id, pid, sid)],
            ..Desktop::default()
        });
    }
    let member =
        |id: &str, name: &str, chief: bool, binding: Option<&str>, desktop: Option<&str>| {
            CrewMember {
                id: id.into(),
                name: name.into(),
                chief: Some(chief),
                agent: Some("claude".into()),
                resolved_agent: "claude".into(),
                profile_id: ProfileID::new(PROFILE),
                binding_session: binding.map(attn_protocol::SessionID::new),
                launch_desktop: desktop.map(|d| LaunchDesktopSetting {
                    desktop_id: Some(d.into()),
                    ..LaunchDesktopSetting::default()
                }),
                revision: 1,
                ..CrewMember::default()
            }
        };
    state.crew = Some(vec![
        member(
            "chief",
            "Chief",
            true,
            Some("chief-day"),
            Some("work/desktop_chief"),
        ),
        member("vesta", "Vesta", false, None, None),
        member("tendril", "Tendril", false, None, None),
    ]);
    let mut world = start(scripted().state(state));
    deliver(&mut world, "/repo/plan.md", DOCUMENT, None);
    snap(&mut world, "sidebar-automations", dark);
}

fn tile_headers(dark: bool, hovered: bool) {
    let mut state = tended_agent(dark);
    if let Some(desktop) = state.desktops.iter_mut().flatten().next() {
        desktop.active_pane_id = "m".into();
    }
    let mut world = start(scripted().state(state));
    deliver(&mut world, "/repo/plan.md", DOCUMENT, None);
    write(&mut world, BOXES);
    if hovered {
        world.gesture(|app| {
            let pill = app
                .runtime
                .find("tile.m.focus")
                .expect("the Focus pill is laid out");
            app.move_to(pill);
        });
    }
    let name = if hovered {
        "tile-headers-focus-hovered"
    } else {
        "tile-headers"
    };
    snap(&mut world, name, dark);
}

fn supervisor_chip(dark: bool, finished: bool) {
    let mut state = initial(dark, document_tile("m", "/repo/plan.md"), Vec::new());
    let (verdict, label, reason) = if finished {
        ("finished", None, "Nothing is left for anyone")
    } else {
        (
            "open",
            Some("unread report"),
            "Its 02:10 report hasn't reached you",
        )
    };
    if let Some(agent) = state.sessions.iter_mut().flatten().next() {
        agent.attention = Some(attn_protocol::SessionAttention {
            verdict: verdict.into(),
            decider: "rule:unread_report".into(),
            reason: reason.into(),
            label: label.map(str::to_owned),
            at: "2026-11-27T21:00:00Z".into(),
            ..Default::default()
        });
    }
    let mut world = start(scripted().state(state));
    write(&mut world, BOXES);
    if finished {
        world.daemon.emit(attn_protocol::SessionClosedMessage {
            session_ledger_entry: SessionLedgerEntry {
                id: attn_protocol::SessionID::new("s-closed"),
                label: "Finish the remaining steps".into(),
                agent: "claude".into(),
                profile_id: ProfileID::new(PROFILE),
                closed_at: Some("2026-11-27T21:00:00Z".into()),
                closed_by: Some("supervisor".into()),
                close_reason: Some("it had finished and its turn was settled".into()),
                last_seen: "2026-11-27T21:00:00Z".into(),
                ..SessionLedgerEntry::default()
            },
            ..attn_protocol::SessionClosedMessage::new()
        });
        world.settle();
    }
    let name = if finished {
        "supervisor-finished-reopen"
    } else {
        "supervisor-opened"
    };
    snap(&mut world, name, dark);
}

fn browser_tile(dark: bool) {
    let tile = json!({
        "type": "tile",
        "tile_id": "w",
        "tile_kind": "browser",
        "tile_params": "https://docs.example.com/attn/guide/desktops-and-tiles",
    });
    let mut world = start(scripted().state(initial(dark, tile, Vec::new())));
    write(&mut world, BOXES);
    snap(&mut world, "browser-tile", dark);
}

const GB: i64 = 1_000_000_000;

fn reading(
    id: &str,
    name: &str,
    health: &str,
    reach: &str,
    busy: f64,
    cores: i64,
) -> MachineReading {
    MachineReading {
        id: id.into(),
        name: name.into(),
        health: attn_protocol::MachineHealth::from_wire(health),
        reach: attn_protocol::MachineReach::from_wire(reach),
        agents: MachineAgents {
            live: 4,
            working: 1,
        },
        vitals: Some(MachineVitals {
            capacity: MachineCapacity {
                cores,
                memory: 32 * GB,
                os: "linux".into(),
                arch: "x86_64".into(),
            },
            cpu_busy_cores: busy,
            cpu_window_ms: 2000,
            load1: busy,
            memory_available: 9_800_000_000,
            disks: vec![MachineDisk {
                path: "/home/me/projects".into(),
                free: 212 * GB,
                total: 994 * GB,
            }],
            ..MachineVitals::default()
        }),
        ..MachineReading::default()
    }
}

/// One agent of the tour's river: the machine it runs on, who delegated it, and about how many
/// cores and gigabytes it uses.
struct Flowing {
    id: &'static str,
    name: &'static str,
    on: &'static str,
    under: Option<&'static str>,
    cores: f64,
    gigabytes: f64,
}

const fn flowing(
    id: &'static str,
    name: &'static str,
    on: &'static str,
    under: Option<&'static str>,
    cores: f64,
    gigabytes: f64,
) -> Flowing {
    Flowing {
        id,
        name,
        on,
        under,
        cores,
        gigabytes,
    }
}

const FLOWING: [Flowing; 14] = [
    flowing("chief", "Chief", "home-id", None, 0.2, 0.6),
    flowing(
        "proof",
        "Proof: attn on small screens",
        "home-id",
        Some("tour"),
        1.6,
        2.1,
    ),
    flowing("tour", "Screenshot tour", "home-id", None, 0.4, 1.1),
    flowing(
        "types",
        "Rust base fixes",
        "sandbox",
        Some("daemon"),
        2.7,
        4.2,
    ),
    flowing("rows", "Garden rows", "sandbox", Some("daemon"), 1.1, 1.9),
    flowing(
        "sync",
        "Build attnsync with continuous checks",
        "sandbox",
        Some("syncs"),
        2.7,
        3.0,
    ),
    flowing("syncs", "Sync between machines", "sandbox", None, 0.5, 0.8),
    flowing("bar", "The title bar gives way", "sandbox", None, 0.9, 1.2),
    flowing(
        "daemon",
        "Convert the daemon to Rust",
        "oma",
        None,
        0.4,
        0.9,
    ),
    flowing(
        "frames",
        "Daemon frame answers",
        "oma",
        Some("daemon"),
        1.4,
        3.4,
    ),
    flowing(
        "files",
        "Desktops and files",
        "oma",
        Some("daemon"),
        1.9,
        2.8,
    ),
    flowing(
        "documents",
        "Documents in Rust",
        "oma",
        Some("daemon"),
        1.2,
        2.2,
    ),
    flowing("builds", "Rust builds", "oma", Some("chief"), 4.4, 4.0),
    flowing("words", "Release notes", "oma", None, 0.7, 0.9),
];

const RIVER_NOW: i64 = 1_800_000_000_000;

/// What `agent` used at the `at`th reading, in cores: it swells and ebbs, and stops at times.
fn swell(agent: &Flowing, at: i64) -> f64 {
    let turn = agent.id.bytes().map(f64::from).sum::<f64>();
    let at = at as f64;
    let slow = (at * 0.09 + turn).sin();
    let fast = (at * 0.31 + turn * 1.7).sin();
    (agent.cores * (1.0 + 0.7 * slow + 0.3 * fast)).max(0.0)
}

fn machine_load(on: &str, readings: std::ops::Range<i64>) -> Value {
    let agents: Vec<&Flowing> = FLOWING.iter().filter(|a| a.on == on).collect();
    let rest = |at: i64| (3.0 + (at as f64 * 0.05).sin()) * if on == "home-id" { 0.4 } else { 2.2 };
    let per = |of: &dyn Fn(i64) -> f64| readings.clone().map(of).collect::<Vec<f64>>();
    let owners: Vec<Value> = agents
        .iter()
        .map(|a| {
            json!({
                "owner": { "kind": "session", "id": a.id, "name": a.name },
                "cpu_cores": per(&|at| swell(a, at)),
                "memory_mb": per(&|_| (a.gigabytes * 1000.0).round())
                    .iter().map(|&m| m as i64).collect::<Vec<_>>(),
            })
        })
        .collect();
    let used: f64 = agents.iter().map(|a| a.gigabytes).sum::<f64>() + 7.0;
    json!({
        "event": "machine_load_result",
        "success": true,
        "load": {
            "now_ms": RIVER_NOW + (readings.end - 1) * 10_000,
            "at_ms": readings.clone().map(|at| RIVER_NOW + at * 10_000).collect::<Vec<_>>(),
            "cpu_cores": per(&|at| rest(at) + agents.iter().map(|a| swell(a, at)).sum::<f64>()),
            "memory_mb": readings.clone().map(|_| (used * 1000.0) as i64).collect::<Vec<_>>(),
            "owners": owners,
        },
    })
}

fn machine_processes(on: &str, filter: Option<&str>) -> Value {
    let process = |pid: i64, command: &str, cpu: f64, memory: f64| {
        json!({
            "pid": pid,
            "started_at": "2026-12-05T14:02:00Z",
            "name": command.split(' ').next().unwrap_or_default(),
            "command": command,
            "user": "victor",
            "cpu_cores": cpu,
            "memory": (memory * 1e9) as i64,
        })
    };
    let holds = |command: &str| filter.is_none_or(|filter| command.contains(filter));
    let group = |owner: Value, cpu: f64, memory: f64, count: i64, of: Vec<Value>| {
        let shown: Vec<Value> = (of.into_iter())
            .filter(|p| holds(p["command"].as_str().unwrap_or_default()))
            .collect();
        let count = if filter.is_some() {
            shown.len() as i64
        } else {
            count
        };
        (count > 0).then(|| {
            let mut group = json!({
                "cpu_cores": cpu,
                "memory": (memory * 1e9) as i64,
                "count": count,
                "processes": shown,
            });
            if !owner.is_null() {
                group["owner"] = owner;
            }
            group
        })
    };
    let mut groups: Vec<Value> = (FLOWING.iter().enumerate())
        .filter(|(_, a)| a.on == on)
        .filter_map(|(n, a)| {
            let (pid, cores) = (41_000 + n as i64 * 100, swell(a, 359));
            let rustc = |name: &str, share: f64, at: i64| {
                process(
                    pid + at,
                    &format!("rustc --crate-name {name} --edition=2024 crates/{name}/src/lib.rs"),
                    cores * share,
                    a.gigabytes * share,
                )
            };
            group(
                json!({ "kind": "session", "id": a.id, "name": a.name }),
                cores,
                a.gigabytes,
                9 + n as i64,
                vec![
                    rustc("attn_store", 0.45, 1),
                    rustc("attn_app", 0.3, 2),
                    rustc("attn_term", 0.15, 3),
                    process(pid + 4, "claude --session-id 483cc9a8", 0.0, 0.23),
                ],
            )
        })
        .collect();
    groups.extend(group(
        json!({ "kind": "attn", "name": "attn" }),
        0.4,
        0.6,
        4,
        vec![process(72_141, "attnd daemon", 0.3, 0.05)],
    ));
    groups.extend(group(
        Value::Null,
        1.2,
        6.4,
        212,
        vec![
            process(1204, "firefox --profile work", 0.9, 3.0),
            process(1377, "Xwayland :0 -rootless", 0.2, 0.3),
        ],
    ));
    json!({
        "event": "machine_processes_result",
        "success": true,
        "processes": { "groups": groups, "total": 400, "cpu_window_ms": 2000 },
    })
}

fn machine(
    id: &str,
    name: &str,
    health: &str,
    reach: &str,
    (cores, memory): (i64, i64),
) -> MachineReading {
    let agents: Vec<&Flowing> = FLOWING.iter().filter(|a| a.on == id).collect();
    let used: f64 = agents.iter().map(|a| a.gigabytes).sum::<f64>() + 7.0;
    let mut machine = reading(id, name, health, reach, 0.0, cores);
    if let Some(vitals) = machine.vitals.as_mut() {
        vitals.capacity.memory = memory * GB;
        vitals.memory_available = memory * GB - (used * 1e9) as i64;
    }
    machine.agents = MachineAgents {
        live: agents.len() as i64,
        working: agents.len() as i64 - 1,
    };
    machine
}

fn machines_typical() -> Vec<MachineReading> {
    vec![
        machine("home-id", "home", "ok", "here", (10, 24)),
        MachineReading {
            reason: Some("17.4 of 22 cores busy".into()),
            ..machine("sandbox", "ai-sandbox", "busy", "reachable", (22, 64))
        },
        machine("oma", "oma", "ok", "reachable", (24, 64)),
    ]
}

fn machines_low() -> Vec<MachineReading> {
    let mut machines = machines_typical();
    machines[2].health = attn_protocol::MachineHealth::Strained;
    machines[2].reason = Some("1.1 GB memory available".into());
    if let Some(vitals) = machines[2].vitals.as_mut() {
        vitals.memory_available = 1_100_000_000;
    }
    machines
}

fn machines_unreachable() -> Vec<MachineReading> {
    let mut machines = machines_typical();
    machines[1].health = attn_protocol::MachineHealth::Unreachable;
    machines[1].reach = attn_protocol::MachineReach::Unreachable;
    machines[1].reason = Some("the bridge is down".into());
    machines[1].vitals = None;
    machines
}

/// How the tour's machines stand before the picture.
#[derive(Clone, Copy, PartialEq)]
enum Recorded {
    /// For the last hour.
    Hour,
    /// Since attn started, 40 seconds ago.
    Started,
}

/// The tile docked at two fifths of the window, or alone in it where `width` says so.
fn machines_world(
    dark: bool,
    machines: Vec<MachineReading>,
    alone: Option<f32>,
    recorded: Recorded,
    home: impl FnOnce(&mut InitialStateMessage),
) -> World {
    let tile = json!({"type": "tile", "tile_id": "machines", "tile_kind": "machines"});
    let mut state = initial(dark, tile.clone(), Vec::new());
    if let Some(desktops) = state.desktops.as_mut() {
        let mut docked = row(vec![pane("a"), tile.clone()]);
        docked["ratio"] = json!(0.6);
        desktops[0].tree_json = if alone.is_some() { tile } else { docked }.to_string();
        desktops[0].active_pane_id = "machines".into();
    }
    if let Some(sessions) = state.sessions.as_mut() {
        sessions.extend(FLOWING.iter().map(|a| Session {
            label: a.name.into(),
            activity: Some(
                "Timing the workspace's builds and checking what the cache reuses".into(),
            ),
            dispatcher_session_id: a.under.map(attn_protocol::SessionID::new),
            delegation_role: a.under.map(|_| attn_protocol::SessionDelegationRole {
                name: "Builder".into(),
                ..Default::default()
            }),
            ..session(a.id, "working")
        }));
    }
    home(&mut state);
    let daemon = scripted().state(state);
    daemon.on("machines_read", move |_: &Request| {
        let machines = (machines.iter().cloned())
            .map(|mut m| {
                let agents = FLOWING.iter().filter(|a| a.on == m.id);
                if let Some(v) = m.vitals.as_mut() {
                    v.cpu_busy_cores = agents.map(|a| swell(a, 359)).sum::<f64>() + 1.6;
                }
                m
            })
            .collect();
        message(MachinesReadResultMessage {
            success: true,
            machines,
            ..MachinesReadResultMessage::new()
        })
    });
    daemon.on("machine_processes", |r: &Request| {
        machine_processes(r["host"].as_str().unwrap_or_default(), r["filter"].as_str())
    });
    daemon.on("machine_load", move |r: &Request| {
        let next = r["since_ms"]
            .as_i64()
            .map(|since| (since - RIVER_NOW) / 10_000 + 1);
        let from = next.unwrap_or(match recorded {
            Recorded::Hour => 0,
            Recorded::Started => 356,
        });
        machine_load(
            r["host"].as_str().unwrap_or_default(),
            from..next.map_or(360, |n| n + 1),
        )
    });
    daemon.on(
        "machine_signal",
        |_: &Request| json!({ "event": "machine_signal_result", "success": true }),
    );
    let mut world = World::start_sized(daemon, (alone.unwrap_or(window().0), window().1));
    world.open_desktop();
    for _ in 0..2 {
        world.advance(std::time::Duration::from_secs(2));
    }
    world
}

fn machines_tile(dark: bool, name: &str, machines: Vec<MachineReading>, alone: Option<f32>) {
    let mut world = machines_world(dark, machines, alone, Recorded::Hour, |_| {});
    snap(&mut world, name, dark);
}

fn machines_started(dark: bool) {
    let mut world = machines_world(dark, machines_typical(), None, Recorded::Started, |_| {});
    snap(&mut world, "machines-started", dark);
}

fn machines_agent(dark: bool) {
    let mut world = machines_world(dark, machines_typical(), None, Recorded::Hour, |_| {});
    click(
        &mut world,
        Target::key("machines.river.oma.name.session-builds"),
    );
    snap(&mut world, "machines-agent", dark);
}

fn machines_machine(dark: bool) {
    let mut world = machines_world(dark, machines_low(), None, Recorded::Hour, |_| {});
    click(&mut world, Target::key("machines.card.oma"));
    snap(&mut world, "machines-machine", dark);
}

fn machines_earlier(dark: bool) {
    let mut world = machines_world(dark, machines_typical(), None, Recorded::Hour, |_| {});
    world.gesture(|app| app.click(Target::key("machines.filter")));
    for _ in 0..4 {
        world.gesture(|app| {
            app.key(KeyEvent {
                key: Key::Left,
                mods: Mods::default(),
            });
        });
    }
    let water = Target::key("machines.river.sandbox.water");
    let [x, y, w, h] = world.screen().bounds(water).expect("the river draws");
    world.gesture(|app| app.move_to((x + w * 0.6, y + h * 0.2)));
    snap(&mut world, "machines-earlier", dark);
}

/// The user allowed one agent more memory than the others, and another is near its limit.
fn machines_limits(dark: bool) {
    let mut world = machines_world(dark, machines_typical(), None, Recorded::Hour, |_| {});
    world.daemon.on("machine_processes", |r: &Request| {
        let host = r["host"].as_str().unwrap_or_default();
        let mut answer = machine_processes(host, r["filter"].as_str());
        let groups = answer["processes"]["groups"].as_array_mut();
        for group in groups.expect("the machine lists groups") {
            let owner = &mut group["owner"];
            let (limit, used) = match owner["id"].as_str() {
                Some("builds") => (57.6, 49.0),
                Some("frames") => (48.0, 44.5),
                Some(_) if host == "oma" => (48.0, 0.0),
                _ => continue,
            };
            owner["memory_limit"] = json!((limit * 1e9) as i64);
            owner["memory_limit_own"] = json!(limit > 48.0);
            if used > 0.0 {
                group["memory"] = json!((used * 1e9) as i64);
            }
        }
        answer
    });
    click(&mut world, Target::key("machines.card.oma"));
    click(&mut world, Target::key("machines.sort.memory"));
    world.advance(std::time::Duration::from_secs(2));
    click(&mut world, Target::key("machines.group.oma.session-frames"));
    snap(&mut world, "machines-limits", dark);
}

fn machines_processes(dark: bool) {
    let mut world = machines_world(dark, machines_typical(), None, Recorded::Hour, |_| {});
    world.gesture(|app| app.click(Target::key("machines.filter")));
    world.gesture(|app| app.type_text("rustc"));
    for _ in 0..2 {
        world.gesture(|app| {
            app.key(KeyEvent {
                key: Key::Down,
                mods: Mods::default(),
            });
        });
    }
    let kill =
        match Keymap::from_setting(None, attn_testkit::platform()).binding(&Action::MachinesKill) {
            Some(Binding::Chord(chord)) => key_event(&chord),
            other => panic!("the kill chord is {other:?}"),
        };
    world.gesture(|app| app.key(kill));
    snap(&mut world, "machines-processes", dark);
}

fn machines_routing(dark: bool) {
    let route = |state: &mut InitialStateMessage| {
        if let Some(settings) = state.settings.as_mut() {
            settings.insert("delegation.routing".into(), "linux".into());
        }
        let outpost = |id: &str, name: &str, groups: &[&str]| attn_protocol::OutpostInfo {
            id: id.into(),
            name: name.into(),
            destination: format!("{name}:22"),
            state: attn_protocol::OutpostState::Connected,
            reach: attn_protocol::OutpostReach::Reachable,
            state_since: "2026-12-01T10:00:00Z".into(),
            groups: Some(groups.iter().map(|g| (*g).to_owned()).collect()),
            ..Default::default()
        };
        state.outposts = Some(vec![
            outpost("oma", "oma", &["linux", "gpu"]),
            outpost("sandbox", "ai-sandbox", &["linux"]),
        ]);
        state.home_name = Some("home".into());
        if let Some(sessions) = state.sessions.as_mut() {
            sessions[1].delegates_to = Some(attn_protocol::SessionDelegatesTo {
                routing: "gpu".into(),
                set_on: sessions[1].id.clone(),
            });
        }
    };
    let mut world = machines_world(dark, machines_typical(), None, Recorded::Hour, route);
    click(&mut world, Target::key("machines.route"));
    snap(&mut world, "machines-routing", dark);
}

/// The prototype's six machines, three of them not ok.
const SIX_MACHINES: [(&str, &str); 6] = [
    ("home", "ok"),
    ("oma", "busy"),
    ("ai-sandbox", "unreachable"),
    ("studio", "ok"),
    ("landing-runner", "strained"),
    ("attn-linux", "ok"),
];

/// Machines named `names`, each with its health: the six of the prototype on s-btczyh at most.
fn machines_of(names: &[(&str, &str)]) -> Vec<MachineReading> {
    names
        .iter()
        .map(|(name, health)| {
            let reach = if *health == "unreachable" {
                "unreachable"
            } else {
                "reachable"
            };
            reading(name, name, health, reach, 2.0, 16)
        })
        .collect()
}

fn machines_button(dark: bool, name: &str, machines: Vec<MachineReading>, card: bool) {
    let state = initial(dark, document_tile("m", "/repo/plan.md"), vec![]);
    let daemon = scripted().state(state);
    daemon.on("machines_read", move |_: &Request| {
        message(MachinesReadResultMessage {
            success: true,
            machines: machines.clone(),
            ..MachinesReadResultMessage::new()
        })
    });
    let mut world = start(daemon);
    deliver(&mut world, "/repo/plan.md", DOCUMENT, None);
    if attn_testkit::mac() {
        world.window_controls_take(MACOS_WINDOW_CONTROLS, 0.0);
    } else {
        world.window_controls_take(0.0, LINUX_CAPTION_BUTTONS);
    }
    if card {
        world.gesture(|app| app.update(|_, tx| tx.focus("titlebar.machines", true)));
    }
    snap(&mut world, name, dark);
}

/// What the window's own controls take of the title bar: macOS's traffic lights at its leading
/// edge, and the minimize, maximize and close buttons Rune's Linux frame draws at its trailing
/// edge (the same receipts as the title bar's wire tests).
const MACOS_WINDOW_CONTROLS: f32 = 74.0;
const LINUX_CAPTION_BUTTONS: f32 = 115.0;

fn settings_machines_health(dark: bool) {
    let mut world = settings_world(
        dark,
        "machines",
        "machines",
        &[],
        |state| {
            state.outposts = Some(vec![OutpostInfo {
                id: "oma".into(),
                name: "oma".into(),
                destination: "me@oma".into(),
                state: attn_protocol::OutpostState::Connected,
                reach: attn_protocol::OutpostReach::Reachable,
                state_since: "2026-10-18T18:00:00Z".into(),
                ..OutpostInfo::default()
            }]);
        },
        |daemon| {
            daemon.on("machines_read", |_: &Request| {
                message(MachinesReadResultMessage {
                    success: true,
                    machines: machines_typical()[..2].to_vec(),
                    ..MachinesReadResultMessage::new()
                })
            });
        },
    );
    world.advance(std::time::Duration::from_secs(1));
    snap(&mut world, "settings-machines-health", dark);
}

fn tile_focus(dark: bool) {
    for style in FocusStyle::ALL {
        let mut world = start(scripted().state(tended_agent(dark)));
        deliver(&mut world, "/repo/plan.md", DOCUMENT, None);
        write(&mut world, BOXES);
        run(&mut world, Action::SetTileFocus { style });
        snap(&mut world, &format!("tile-focus-{}", style.name()), dark);
    }
}

const BOXES: &str = "╭───────╮ ┌───────┐\r\n│ round │ │ box   │\r\n╰───────╯ └───────┘\r\n";

fn tended_agent(dark: bool) -> InitialStateMessage {
    let tended = Seed {
        claimed: true,
        tender: Some(PartyView {
            name: "Builder".into(),
            r#ref: attn_protocol::PartyRef::new("session:s0"),
            session_id: Some(attn_protocol::SessionID::new("s0")),
        }),
        ..seed("s-one", "Colors in one place", "growing", None)
    };
    let mut state = initial(dark, document_tile("m", "/repo/plan.md"), vec![tended]);
    state.asks = Some(vec![Ask {
        id: "a-cache".into(),
        session_id: attn_protocol::SessionID::new("s0"),
        subject: "Cache store".into(),
        base_dir: "/repo".into(),
        created_at: "2026-11-17T09:00:00Z".into(),
        ..Ask::default()
    }]);
    state
}

/// Agent tiles at three widths: an orchestrator on the machine it delegates to, one that delegates
/// to another machine, one whose machine is offline, and one with a pull request.
fn agent_sublines(dark: bool) {
    const TITLE: &str =
        "Bots without a model say so on the error card and offer the settings page that fixes it";
    let agents = [
        (
            "w",
            "Bots error card · Orchestrator",
            "sandbox",
            "ai-sandbox",
            TITLE,
        ),
        (
            "m",
            "Bots error card · Orchestrator",
            "sandbox",
            "ai-sandbox",
            TITLE,
        ),
        (
            "e",
            "Bridge transport · Orchestrator",
            "sandbox",
            "oma",
            TITLE,
        ),
        (
            "n",
            "Bots error card · Orchestrator",
            "sandbox",
            "ai-sandbox",
            TITLE,
        ),
        (
            "o",
            "Bridge transport · Orchestrator",
            "sandbox",
            "oma",
            TITLE,
        ),
        ("x", "Phone build · Orchestrator", "gpu", "here", TITLE),
        (
            "s",
            "Release train · Orchestrator",
            "sandbox",
            "ai-sandbox",
            "Release notes",
        ),
    ];
    let tended = |(leaf, _, _, _, title): &(&str, &str, &str, &str, &str)| Seed {
        claimed: true,
        tender: Some(PartyView {
            name: "Orchestrator".into(),
            r#ref: attn_protocol::PartyRef::new(format!("session:x-{leaf}")),
            session_id: Some(attn_protocol::SessionID::new(format!("x-{leaf}"))),
        }),
        ..seed(&format!("s-{leaf}"), title, "growing", None)
    };
    let mut state = initial(
        dark,
        document_tile("d", "/repo/plan.md"),
        agents.iter().map(tended).collect(),
    );
    for seed in state.seeds.iter_mut().flatten().filter(|s| s.id == "s-n") {
        seed.plot_progress = Some(SeedPlotProgress {
            total: 7,
            done: 3,
            growing: 1,
            ..SeedPlotProgress::default()
        });
    }
    state.seeds.get_or_insert_default().push(Seed {
        claimed: true,
        tender: Some(PartyView {
            name: "Orchestrator".into(),
            r#ref: attn_protocol::PartyRef::new("session:x-n"),
            session_id: Some(attn_protocol::SessionID::new("x-n")),
        }),
        ..seed(
            "s-n-child",
            "Offer the settings page",
            "growing",
            Some("s-n"),
        )
    });
    let outpost = |id: &str, name: &str, reach: &str| attn_protocol::OutpostInfo {
        id: id.into(),
        name: name.into(),
        destination: format!("{name}:22"),
        state: attn_protocol::OutpostState::Connected,
        reach: attn_protocol::OutpostReach::from_wire(reach),
        state_since: "2026-12-01T10:00:00Z".into(),
        ..Default::default()
    };
    state.outposts = Some(vec![
        outpost("sandbox", "ai-sandbox", "reachable"),
        outpost("oma", "oma", "reachable"),
        outpost("gpu", "gpu-workstation", "unreachable"),
    ]);
    state.home_name = Some("home".into());
    for (leaf, label, host, routing, _) in agents {
        let id = format!("x-{leaf}");
        state.sessions.get_or_insert_default().push(Session {
            label: label.into(),
            host: Some(host.into()),
            delegation_role: Some(attn_protocol::SessionDelegationRole {
                name: "Orchestrator".into(),
                builtin: Some(attn_protocol::BuiltinDelegationRole::Orchestrator),
                icon: Some("spark".into()),
            }),
            delegates_to: Some(attn_protocol::SessionDelegatesTo {
                routing: routing.into(),
                set_on: attn_protocol::SessionID::new(id.clone()),
            }),
            usage: (leaf == "e").then(|| SessionUsage {
                cost_usd: Some(4.2),
                total_tokens: 1_248_000,
                ..SessionUsage::default()
            }),
            pull_requests: (leaf == "e").then(|| {
                vec![SessionPullRequest {
                    repository: "github.com/victorarias/attn".into(),
                    number: 812,
                    title: Some("Bridge transport moves to Rust".into()),
                    url: "https://github.com/victorarias/attn/pull/812".into(),
                    state: "open".into(),
                    created_at: "2026-11-17T09:00:00Z".into(),
                    ..SessionPullRequest::default()
                }]
            }),
            ..session(&id, "working")
        });
    }
    if let Some(desktop) = state.desktops.iter_mut().flatten().next() {
        desktop.panes = agents
            .iter()
            .map(|(leaf, ..)| agent_pane(DESKTOP, leaf, &format!("x-{leaf}")))
            .collect();
        desktop.active_pane_id = "w".into();
        desktop.tree_json = below(
            pane("w"),
            below(
                row(vec![pane("m"), pane("e")]),
                row(vec![pane("n"), pane("o"), pane("x"), pane("s")]),
            ),
        )
        .to_string();
    }
    let mut world = start(scripted().state(state));
    snap(&mut world, "agent-sublines", dark);
}

fn shelf(dark: bool, hovered: bool) {
    let mut world = shelf_world(dark);
    if hovered {
        world.gesture(|app| {
            if let Some(frame) = app.runtime.find("shelf.frame") {
                app.move_to(frame);
            }
        });
    }
    snap(
        &mut world,
        if hovered {
            "shelf-width-control"
        } else {
            "shelf"
        },
        dark,
    );
}

fn shelf_world(dark: bool) -> World {
    let mut state = initial(dark, document_tile("m", "/repo/plan.md"), vec![]);
    let named = |id: &str, label: &str, agent: &str, status: &str| Session {
        label: label.into(),
        agent: agent.into(),
        ..session(id, status)
    };
    state.sessions.get_or_insert_default().extend([
        named("x-r", "reviewer", "claude", "waiting_input"),
        named("x-sh", "shell", "shell", "idle"),
        named("x-w", "builder", "claude", "working"),
        named("x-i", "scout", "codex", "idle"),
    ]);
    if let Some(desktop) = state.desktops.iter_mut().flatten().next() {
        desktop.panes = vec![
            agent_pane(DESKTOP, "r", "x-r"),
            agent_pane(DESKTOP, "sh", "x-sh"),
            agent_pane(DESKTOP, "w", "x-w"),
            agent_pane(DESKTOP, "i", "x-i"),
        ];
        desktop.active_pane_id = "r".into();
        desktop.tree_json = row(vec![
            pane("r"),
            pane("sh"),
            document_tile("m", "/repo/plan.md"),
            pane("w"),
            pane("i"),
        ])
        .to_string();
    }
    if let Some(settings) = state.settings.as_mut() {
        settings.insert("narrowest_tile_cols".into(), "40".into());
    }
    let mut world = start(scripted().state(state));
    deliver(&mut world, "/repo/plan.md", DOCUMENT, None);
    world
}

fn shelf_peek(dark: bool) {
    let mut world = shelf_world(dark);
    world.resize((window().0.min(900.0), 600.0));
    let entry = ["w", "i", "sh", "r", "m"]
        .iter()
        .map(|leaf| format!("shelf.entry.{leaf}"))
        .find(|key| world.runtime().presented(key).is_some());
    if let Some(entry) = entry {
        world.gesture(|app| {
            let at = app.runtime.find(&entry).expect("the entry is laid out");
            app.move_to(at);
        });
    }
    world.advance(std::time::Duration::from_millis(400));
    snap(&mut world, "shelf-peek", dark);
}

fn shelf_stack(dark: bool) {
    let role = |builtin: &str| {
        Some(attn_protocol::SessionDelegationRole {
            name: builtin.into(),
            builtin: Some(attn_protocol::BuiltinDelegationRole::from_wire(builtin)),
            ..Default::default()
        })
    };
    let agents = [
        ("ch", "chief", "idle", role("orchestrator")),
        ("rv", "reviewer", "working", role("reviewer")),
        ("sc", "scout", "waiting_input", role("pathfinder")),
        ("bd", "builder", "working", role("builder")),
        ("ld", "land-on-main: verify perf", "pending_approval", None),
    ];
    let shells = [("ts", "tests"), ("sh", "shell"), ("bl", "builder logs")];
    let mut state = initial(dark, document_tile("m", "/repo/plan.md"), vec![]);
    let sessions = state.sessions.get_or_insert_default();
    sessions.extend(agents.iter().map(|(id, label, status, role)| Session {
        label: (*label).into(),
        agent: "claude".into(),
        delegation_role: role.clone(),
        ..session(&format!("x-{id}"), status)
    }));
    sessions.extend(shells.map(|(id, label)| Session {
        label: label.into(),
        agent: "shell".into(),
        ..session(&format!("x-{id}"), "idle")
    }));
    if let Some(desktop) = state.desktops.iter_mut().flatten().next() {
        desktop.panes = agents
            .iter()
            .map(|(id, ..)| *id)
            .chain(shells.iter().map(|(id, _)| *id))
            .map(|id| agent_pane(DESKTOP, id, &format!("x-{id}")))
            .collect();
        desktop.active_pane_id = "bl".into();
        desktop.tree_json = row(vec![
            pane("ch"),
            below(pane("rv"), pane("ts")),
            pane("sh"),
            document_tile("m", "/repo/plan.md"),
            below(
                pane("bd"),
                below(
                    pane("bl"),
                    below(pane("ld"), document_tile("n", "/repo/notes.md")),
                ),
            ),
            pane("sc"),
        ])
        .to_string();
    }
    let mut world = start(scripted().state(state));
    deliver(&mut world, "/repo/plan.md", DOCUMENT, None);
    deliver_to(&mut world, "n", "/repo/notes.md", DOCUMENT, None);
    snap(&mut world, "shelf-stack", dark);
    world.resize((900.0, 600.0));
    snap(&mut world, "shelf-folded", dark);
}

fn shelf_width_label(dark: bool) {
    let mut world = shelf_world(dark);
    run(&mut world, Action::ShelfFewerTiles);
    snap(&mut world, "shelf-width-label", dark);
}

fn focus_review(world: &mut World) {
    let [x, y, w, _] = world
        .screen()
        .bounds(Target::key("tile.m.review.keys"))
        .expect("the review's key line");
    world.gesture(|app| app.click_at((x + w - 12.0, y + 12.0)));
}

fn review_stop(dark: bool) {
    let mut world = review_alone(dark);
    snap(&mut world, "review-stop", dark);
}

fn with_document(dark: bool) -> World {
    with_document_and(dark, |_| {})
}

fn with_document_and(dark: bool, answers: impl FnOnce(&Daemon)) -> World {
    garden_world_and(dark, seeds(), answers)
}

fn log_note(id: &str, kind: &str, body: &str, at: &str) -> SeedNote {
    SeedNote {
        id: id.into(),
        kind: kind.into(),
        body: body.into(),
        created_at: at.into(),
        author: ActorView {
            name: "reviewer".into(),
            r#ref: attn_protocol::ActorRef::new("session:s0"),
        },
        ..SeedNote::default()
    }
}

fn garden_world(dark: bool, seeds: Vec<Seed>) -> World {
    garden_world_and(dark, seeds, |_| {})
}

fn garden_world_and(dark: bool, seeds: Vec<Seed>, answers: impl FnOnce(&Daemon)) -> World {
    garden_world_beside(dark, document_tile("m", "/repo/plan.md"), seeds, answers)
}

fn garden_world_beside(
    dark: bool,
    tile: Value,
    seeds: Vec<Seed>,
    answers: impl FnOnce(&Daemon),
) -> World {
    let daemon = scripted().state(initial(dark, tile, seeds.clone()));
    answers(&daemon);
    answer_search(&daemon, seeds.clone());
    let known = seeds;
    daemon.on("seed_document_get", move |r: &Request| {
        let notes = if r["seed_id"] == "s-one" {
            vec![
                log_note(
                    "n-2",
                    "note",
                    "A menu row is 29 pt.",
                    "2026-11-13T09:10:00Z",
                ),
                log_note("n-1", "move", "tended", "2026-11-13T09:05:00Z"),
            ]
        } else {
            Vec::new()
        };
        message(SeedDocumentGetResultMessage {
            request_id: r["request_id"].as_str().unwrap_or_default().into(),
            success: true,
            document: known
                .iter()
                .find(|s| s.id == r["seed_id"])
                .cloned()
                .map(|seed| SeedDocument {
                    seed,
                    notes_total: notes.len() as i64,
                    notes,
                    ..SeedDocument::default()
                }),
            ..SeedDocumentGetResultMessage::new()
        })
    });
    daemon.on("get_command_usage", |r: &Request| {
        message(GetCommandUsageResultMessage {
            request_id: r["request_id"].as_str().unwrap_or_default().into(),
            profile_id: ProfileID::new(r["profile_id"].as_str().unwrap_or_default()),
            success: true,
            ..GetCommandUsageResultMessage::new()
        })
    });
    let mut world = start(daemon);
    deliver(&mut world, "/repo/plan.md", DOCUMENT, None);
    world
}

fn answer_search(daemon: &Daemon, seeds: Vec<Seed>) {
    daemon.on("garden_search", move |r: &Request| {
        let term = r["terms"][0].as_str().unwrap_or_default();
        let hits: Vec<GardenSearchHit> = seeds
            .iter()
            .filter_map(|seed| search_hit(seed, term))
            .collect();
        message(GardenSearchResultMessage {
            request_id: r["request_id"].as_str().unwrap_or_default().into(),
            success: true,
            total: hits.len() as i64,
            hits,
            ..GardenSearchResultMessage::new()
        })
    });
}

fn search_hit(seed: &Seed, term: &str) -> Option<GardenSearchHit> {
    let find = |text: &str| text.to_ascii_lowercase().find(term);
    let range = |at: usize| {
        Some(vec![GardenSearchRange {
            start: at as i64,
            end: (at + term.len()) as i64,
        }])
    };
    let in_title = find(&seed.title);
    let line = seed.body.lines().find(|line| find(line).is_some());
    if in_title.is_none() && line.is_none() {
        return None;
    }
    Some(GardenSearchHit {
        seed: seed.clone(),
        r#where: if in_title.is_some() { "title" } else { "body" }.into(),
        id_hit: false,
        title_ranges: in_title.and_then(range),
        snippet: line.map(str::to_owned),
        snippet_ranges: line.and_then(find).and_then(range),
        plot_title: None,
    })
}

fn open_dock_on_all(world: &mut World) {
    press(world, Action::BoardOpen);
    click(world, Target::key("garden.dock.lens"));
}

fn open_garden_on_all(world: &mut World) {
    press(world, Action::BoardOpen);
    click(world, Target::role("button").name("Expand the garden"));
    click(world, Target::key("garden.lens.all"));
}

fn garden(dark: bool) {
    let mut world = with_document(dark);
    open_garden_on_all(&mut world);
    click(&mut world, Target::key("garden.row.s-plot"));
    snap(&mut world, "garden", dark);
}

fn garden_dock(dark: bool) {
    let mut world = with_document(dark);
    open_dock_on_all(&mut world);
    snap(&mut world, "garden-dock", dark);
}

fn garden_seed(dark: bool) {
    let mut world = with_document(dark);
    open_garden_on_all(&mut world);
    click(&mut world, Target::key("garden.row.s-plot"));
    click(&mut world, Target::key("garden.row.s-one"));
    snap(&mut world, "garden-seed", dark);
}

fn garden_dock_seed(dark: bool) {
    let mut world = with_document(dark);
    open_dock_on_all(&mut world);
    click(&mut world, Target::key("garden.row.s-plot"));
    click(&mut world, Target::key("garden.row.s-one"));
    snap(&mut world, "garden-dock-seed", dark);
}

fn garden_empty(dark: bool) {
    let mut world = garden_world(dark, Vec::new());
    press(&mut world, Action::BoardOpen);
    click(&mut world, Target::role("button").name("Expand the garden"));
    snap(&mut world, "garden-empty", dark);
}

fn garden_dock_empty(dark: bool) {
    let mut world = garden_world(dark, Vec::new());
    press(&mut world, Action::BoardOpen);
    snap(&mut world, "garden-dock-empty", dark);
}

fn garden_dock_plot(dark: bool) {
    let mut world = with_document(dark);
    open_dock_on_all(&mut world);
    click(&mut world, Target::key("garden.row.s-plot"));
    snap(&mut world, "garden-dock-plot", dark);
}

fn garden_board(dark: bool) {
    let mut world = with_document(dark);
    press(&mut world, Action::BoardOpen);
    click(&mut world, Target::role("button").name("Expand the garden"));
    click(&mut world, Target::key("garden.view.board"));
    snap(&mut world, "garden-board", dark);
}

fn garden_board_plot(dark: bool) {
    let mut world = with_document(dark);
    press(&mut world, Action::BoardOpen);
    world.gesture(|app| app.click(Target::role("button").name("Expand the garden")));
    world.gesture(|app| app.click(Target::key("garden.view.board")));
    world.gesture(|app| app.click(Target::key("garden.board.drill.s-plot")));
    tap(&mut world, Key::Tab);
    snap(&mut world, "garden-board-plot", dark);
}

fn garden_beds_world(dark: bool) -> World {
    let beds = vec![
        GardenBed {
            id: "b-attn01".into(),
            profile_id: ProfileID::new(PROFILE),
            name: "attn".into(),
            slug: "attn".into(),
            note: Some("Desktop app, daemon & CLI".into()),
            repos: vec!["attn".into()],
            created_at: "2026-11-13T09:00:00Z".into(),
            updated_at: "2026-11-13T09:00:00Z".into(),
        },
        GardenBed {
            id: "b-rel001".into(),
            profile_id: ProfileID::new(PROFILE),
            name: "relay".into(),
            slug: "relay".into(),
            note: Some("Cloud relay & gateway".into()),
            repos: vec!["cloud-relay".into()],
            created_at: "2026-11-13T09:00:00Z".into(),
            updated_at: "2026-11-13T09:00:00Z".into(),
        },
        GardenBed {
            id: "b-mob001".into(),
            profile_id: ProfileID::new(PROFILE),
            name: "mobile".into(),
            slug: "mobile".into(),
            note: None,
            repos: vec!["mobile".into()],
            created_at: "2026-11-13T09:00:00Z".into(),
            updated_at: "2026-11-13T09:00:00Z".into(),
        },
    ];
    let bed_seeds = vec![
        Seed {
            id: "s-g7k2m1".into(),
            profile_id: ProfileID::new(PROFILE),
            title: "Garden organization & Beds".into(),
            status: "growing".into(),
            claimed: true,
            bed_id: Some("b-attn01".into()),
            bed: Some("attn".into()),
            pulse: Some("Step 4 UI verified · awaiting final sign-off".into()),
            body: "Keep multi-project gardens calm with curated Beds, Now/Triage/All lenses, and one-line seed pulses.".into(),
            tender: Some(PartyView {
                name: "waiting_input agent".into(),
                r#ref: attn_protocol::PartyRef::new("session:s1"),
                session_id: Some(attn_protocol::SessionID::new("s1")),
            }),
            plot_progress: Some(SeedPlotProgress {
                total: 2,
                done: 1,
                growing: 1,
                ..SeedPlotProgress::default()
            }),
            created_at: "2026-11-13T08:00:00Z".into(),
            updated_at: "2026-11-13T09:18:00Z".into(),
            rev: 3,
            ..Seed::default()
        },
        Seed {
            id: "s-g7k2c1".into(),
            profile_id: ProfileID::new(PROFILE),
            edges: vec![SeedEdge {
                kind: "part-of".into(),
                to: "s-g7k2m1".into(),
            }],
            title: "Curated Beds & repo auto-routing".into(),
            status: "harvested".into(),
            bed_id: Some("b-attn01".into()),
            bed: Some("attn".into()),
            created_at: "2026-11-13T08:05:00Z".into(),
            updated_at: "2026-11-13T08:45:00Z".into(),
            rev: 2,
            ..Seed::default()
        },
        Seed {
            id: "s-g7k2c2".into(),
            profile_id: ProfileID::new(PROFILE),
            edges: vec![SeedEdge {
                kind: "part-of".into(),
                to: "s-g7k2m1".into(),
            }],
            title: "Calm List, Board & Dock UI".into(),
            status: "growing".into(),
            claimed: true,
            bed_id: Some("b-attn01".into()),
            bed: Some("attn".into()),
            pulse: Some("Visual polish verified in dark and light".into()),
            tender: Some(PartyView {
                name: "waiting_input agent".into(),
                r#ref: attn_protocol::PartyRef::new("session:s1"),
                session_id: Some(attn_protocol::SessionID::new("s1")),
            }),
            created_at: "2026-11-13T08:50:00Z".into(),
            updated_at: "2026-11-13T09:18:00Z".into(),
            rev: 1,
            ..Seed::default()
        },
        Seed {
            id: "s-r4n9p2".into(),
            profile_id: ProfileID::new(PROFILE),
            title: "Home gateway reconnect storms".into(),
            status: "growing".into(),
            claimed: true,
            bed_id: Some("b-rel001".into()),
            bed: Some("relay".into()),
            pulse: Some("Waiting for approval to roll out prod relay".into()),
            tender: Some(PartyView {
                name: "pending_approval agent".into(),
                r#ref: attn_protocol::PartyRef::new("session:s2"),
                session_id: Some(attn_protocol::SessionID::new("s2")),
            }),
            created_at: "2026-11-13T07:30:00Z".into(),
            updated_at: "2026-11-13T09:05:00Z".into(),
            rev: 2,
            ..Seed::default()
        },
        Seed {
            id: "s-m3q8d1".into(),
            profile_id: ProfileID::new(PROFILE),
            title: "TestFlight push notifications".into(),
            status: "growing".into(),
            claimed: true,
            bed_id: Some("b-mob001".into()),
            bed: Some("mobile".into()),
            pulse: Some("Building archive for build 142".into()),
            tender: Some(PartyView {
                name: "working agent".into(),
                r#ref: attn_protocol::PartyRef::new("session:s0"),
                session_id: Some(attn_protocol::SessionID::new("s0")),
            }),
            created_at: "2026-11-13T06:00:00Z".into(),
            updated_at: "2026-11-13T09:12:00Z".into(),
            rev: 1,
            ..Seed::default()
        },
        Seed {
            id: "s-f2w6b8".into(),
            profile_id: ProfileID::new(PROFILE),
            title: "Worktree sweep edge case on detached HEAD".into(),
            status: "growing".into(),
            claimed: false,
            bed_id: Some("b-attn01".into()),
            bed: Some("attn".into()),
            created_at: "2026-11-08T09:00:00Z".into(),
            updated_at: "2026-11-08T09:00:00Z".into(),
            rev: 1,
            ..Seed::default()
        },
        Seed {
            id: "s-q5j3h7".into(),
            profile_id: ProfileID::new(PROFILE),
            title: "Outpost binary auto-prune".into(),
            status: "planted".into(),
            ready: true,
            created_at: "2026-11-10T09:00:00Z".into(),
            updated_at: "2026-11-10T09:00:00Z".into(),
            rev: 1,
            ..Seed::default()
        },
        Seed {
            id: "s-a101x".into(),
            profile_id: ProfileID::new(PROFILE),
            title: "Daily main review".into(),
            status: "growing".into(),
            claimed: true,
            automation_id: Some(7),
            pulse: Some("Reading 6 commits landed since yesterday".into()),
            created_at: "2026-11-13T09:00:00Z".into(),
            updated_at: "2026-11-13T09:15:00Z".into(),
            rev: 1,
            ..Seed::default()
        },
    ];
    let mut state = initial(dark, document_tile("m", "/repo/plan.md"), bed_seeds.clone());
    state.garden_beds = Some(beds);
    let daemon = scripted().state(state);
    let known = bed_seeds;
    daemon.on("seed_document_get", move |r: &Request| {
        message(SeedDocumentGetResultMessage {
            request_id: r["request_id"].as_str().unwrap_or_default().into(),
            success: true,
            document: known
                .iter()
                .find(|s| s.id == r["seed_id"])
                .cloned()
                .map(|seed| SeedDocument {
                    seed,
                    notes_total: 1,
                    notes: vec![log_note(
                        "n-beds",
                        "note",
                        "Step 3 landed; the list, the board and the dock show beds.",
                        "2026-11-13T09:16:00Z",
                    )],
                    ..SeedDocument::default()
                }),
            ..SeedDocumentGetResultMessage::new()
        })
    });
    let mut world = start(daemon);
    deliver(&mut world, "/repo/plan.md", DOCUMENT, None);
    world
}

fn garden_beds_list(dark: bool) {
    let mut world = garden_beds_world(dark);
    press(&mut world, Action::BoardOpen);
    click(&mut world, Target::role("button").name("Expand the garden"));
    click(&mut world, Target::key("garden.row.s-g7k2m1"));
    snap(&mut world, "garden-beds-list", dark);
}

fn garden_beds_board(dark: bool) {
    let mut world = garden_beds_world(dark);
    press(&mut world, Action::BoardOpen);
    click(&mut world, Target::role("button").name("Expand the garden"));
    click(&mut world, Target::key("garden.view.board"));
    snap(&mut world, "garden-beds-board", dark);
}

fn garden_beds_dock(dark: bool) {
    let mut world = garden_beds_world(dark);
    press(&mut world, Action::BoardOpen);
    snap(&mut world, "garden-beds-dock", dark);
}

fn garden_seed_resume_unreachable(dark: bool) {
    let mut seeds = seeds();
    let one = seeds
        .iter_mut()
        .find(|s| s.id == "s-one")
        .expect("the fixture holds s-one");
    one.continuation = Some(SeedContinuation {
        agent: "codex".into(),
        cwd: "/repo".into(),
        directory_state: "unreachable".into(),
        outpost: Some("studio".into()),
        resume_available: false,
        resume_reason: Some(
            "outpost \"studio\" is unreachable; Resume returns when it is back".into(),
        ),
        ..SeedContinuation::default()
    });
    let mut world = garden_world(dark, seeds);
    open_garden_on_all(&mut world);
    world.gesture(|app| app.click(Target::key("garden.row.s-plot")));
    world.gesture(|app| app.click(Target::key("garden.row.s-one")));
    for _ in 0..80 {
        if world.screen().focused().and_then(|n| n.name).as_deref() == Some("Resume on studio") {
            break;
        }
        tap(&mut world, Key::Tab);
    }
    snap(&mut world, "garden-seed-resume-unreachable", dark);
}

fn garden_board_menu(dark: bool) {
    let mut world = with_document(dark);
    press(&mut world, Action::BoardOpen);
    click(&mut world, Target::role("button").name("Expand the garden"));
    click(&mut world, Target::key("garden.view.board"));
    click(&mut world, Target::key("garden.board.card.s-loose"));
    snap(&mut world, "garden-board-menu", dark);
}

fn garden_dock_search_full(dark: bool) {
    let many = (0..40)
        .map(|n| {
            seed(
                &format!("s-row{n:02}"),
                &format!("Every row of the list reads its state from one place, part {n}"),
                if n % 3 == 0 { "growing" } else { "planted" },
                None,
            )
        })
        .collect();
    let mut world = garden_world(dark, many);
    press(&mut world, Action::BoardOpen);
    click(&mut world, Target::key("garden.search.field"));
    world.gesture(|app| app.type_text("row"));
    snap(&mut world, "garden-dock-search-full", dark);
}

fn garden_dock_search(dark: bool) {
    let mut world = with_document(dark);
    press(&mut world, Action::BoardOpen);
    click(&mut world, Target::key("garden.search.field"));
    world.gesture(|app| app.type_text("row"));
    snap(&mut world, "garden-dock-search", dark);
    world.gesture(|app| app.type_text(" is:"));
    snap(&mut world, "garden-dock-search-filter", dark);
}

fn body_answers() -> Vec<Seed> {
    let check = |id: &str, state: &str| SeedCheck {
        id: id.into(),
        state: state.into(),
        text: "The smoke test passes on the new build.".into(),
        ..SeedCheck::default()
    };
    vec![
        seed(
            "s-cache",
            "Roll out the cache to the production region in Tokyo 東京本番環境",
            "growing",
            None,
        ),
        seed(
            "s-queue",
            "Roll out the cache to the production region in Osaka 大阪本番環境",
            "growing",
            None,
        ),
        Seed {
            body: "Run the smoke test".into(),
            tender: Some(PartyView {
                name: "Builder".into(),
                r#ref: attn_protocol::PartyRef::new("session:s0"),
                session_id: Some(attn_protocol::SessionID::new("s0")),
            }),
            checks: Some(vec![check("C1", "confirmed"), check("C2", "open")]),
            ..seed("s-twinc", "Verify the rollout", "growing", Some("s-cache"))
        },
        Seed {
            body: "Run the smoke test".into(),
            ..seed("s-twinq", "Verify the rollout", "planted", Some("s-queue"))
        },
        Seed {
            body: "Before the switch, every region drains its old workers, and the deploy waits \
                   on the health endpoint for each of them. Then the smoke test runs against the \
                   canary for ten minutes, reading error rates, cold-start latency and the \
                   cache's hit ratio from the dashboards before anyone widens the rollout."
                .into(),
            ..seed(
                "s-canary",
                "Canary the new region before the whole fleet moves",
                "planted",
                Some("s-cache"),
            )
        },
        Seed {
            body: "切换之前，每个区域先排空旧的工作进程，部署会等待每个实例的健康检查通过。\
                   然后对金丝雀实例运行 smoke 测试十分钟，并从仪表盘读取错误率、冷启动延迟\
                   和缓存命中率，确认无误后才扩大发布范围。"
                .into(),
            ..seed("s-cjk", "区域发布检查", "planted", Some("s-queue"))
        },
    ]
}

fn garden_search_body(dark: bool, expanded: bool) {
    let mut world = garden_world(dark, body_answers());
    press(&mut world, Action::BoardOpen);
    if expanded {
        click(&mut world, Target::role("button").name("Expand the garden"));
    }
    click(&mut world, Target::key("garden.search.field"));
    world.gesture(|app| app.type_text("smoke"));
    snap(
        &mut world,
        if expanded {
            "garden-search-body"
        } else {
            "garden-dock-search-body"
        },
        dark,
    );
}

fn garden_seed_tile(dark: bool) {
    let tile = json!({
        "type": "tile",
        "tile_id": "seed",
        "tile_kind": "seed",
        "tile_params": "s-one",
        "tile_session_id": "s0",
    });
    let mut world = garden_world_beside(dark, tile, seeds(), |_| {});
    snap(&mut world, "garden-seed-tile", dark);
}

fn settings_page(dark: bool) {
    let mut world = with_document(dark);
    press(&mut world, Action::UiOpenSettings);
    click(&mut world, Target::role("button").name("Appearance"));
    snap(&mut world, "settings", dark);
}

fn settings_agents(dark: bool) {
    let mut world = with_document(dark);
    press(&mut world, Action::UiOpenSettings);
    click(&mut world, Target::key("settings.nav.agents"));
    snap(&mut world, "settings-agents", dark);
}

fn settings_chat(dark: bool) {
    let account = |agent: &str, status: &str| attn_protocol::ChatProvider {
        id: agent.into(),
        name: agent.into(),
        kind: agent.into(),
        status: attn_protocol::ChatProviderStatus::from_wire(status),
        account: (status == "ready").then(|| "me@example.com".into()),
        can_sign_out: (status == "ready" || status == "unconfirmed").then_some(true),
        can_install: (status == "not_installed").then_some(true),
        version: (status == "not_installed").then(|| "1.5.27".into()),
        sign_in: vec!["terminal".into()],
        ..Default::default()
    };
    let mut world = settings_world(
        dark,
        "chat",
        "",
        &[
            ("chat_agents_enabled", "true"),
            ("new_chat_harness", "claude"),
        ],
        |_| {},
        |daemon| {
            let chat_only = |id: &str, name: &str| attn_protocol::Harness {
                id: id.into(),
                name: name.into(),
                chat: Some(attn_protocol::HarnessAdapter {
                    installation: attn_protocol::HarnessInstallation::Installed,
                    offered: true,
                    ..attn_protocol::HarnessAdapter::default()
                }),
                ..Default::default()
            };
            let mut list = attn_testkit::built_in_harnesses();
            for harness in &mut list {
                harness.chat = harness.terminal.clone();
            }
            list.push(chat_only("agy", "agy"));
            list.push(chat_only("opencode", "OpenCode"));
            daemon.set_harnesses(list);
            daemon.on("chat_providers", move |request| {
                let host = request["host"].as_str().unwrap_or_default().to_owned();
                let agent = request["agent"].as_str().unwrap_or_default().to_owned();
                let status = match (host.is_empty(), agent.as_str()) {
                    (true, "claude") | (false, "codex") => "ready",
                    (_, "agy") => "not_installed",
                    (_, "opencode") => "unconfirmed",
                    _ => "signed_out",
                };
                message(attn_protocol::ChatProvidersResultMessage {
                    host,
                    agent: agent.clone(),
                    provider: Some(account(&agent, status)),
                    success: true,
                    ..attn_protocol::ChatProvidersResultMessage::new()
                })
            });
            daemon.on("harness_models", |r: &Request| {
                let harness = r["harness"].as_str().unwrap_or_default().to_owned();
                let model = |id: &str, name: &str, default: bool| HarnessModel {
                    harness: harness.clone(),
                    id: id.into(),
                    name: name.into(),
                    access: attn_protocol::ModelCapabilitySupport::Unknown,
                    effort_support: attn_protocol::ModelCapabilitySupport::Supported,
                    effort_levels: ["low", "medium", "high"].map(String::from).to_vec(),
                    default_effort: Some("medium".into()),
                    default: default.then_some(true),
                    tier_source: attn_protocol::ModelTierSource::None,
                    ..HarnessModel::default()
                };
                message(HarnessModelsResultMessage {
                    request_id: r["request_id"].as_str().unwrap_or_default().into(),
                    success: true,
                    models: vec![
                        model("sonnet", "Sonnet", true),
                        model("opus", "Opus", false),
                    ],
                    ..HarnessModelsResultMessage::new()
                })
            });
            daemon.on("get_settings", |_| {
                message(attn_protocol::SettingsReadResultMessage {
                    machine: "outpost-1".into(),
                    settings: Some(attn_protocol::SettingsListResult {
                        entries: vec![attn_protocol::SettingEntry {
                            key: "agy_chat_executable".into(),
                            value: Some("/opt/agy/bin/agy".into()),
                            ..Default::default()
                        }],
                        ..Default::default()
                    }),
                    success: true,
                    ..attn_protocol::SettingsReadResultMessage::new()
                })
            });
            daemon.on("chat_sign_in", |_| {
                message(attn_protocol::ChatSignInResultMessage {
                    sign_in: Some(attn_protocol::ChatSignIn {
                        provider: "codex".into(),
                        flow: "flow-1".into(),
                        phase: attn_protocol::ChatSignInPhase::Waiting,
                        command: Some(vec!["codex".into(), "login".into()]),
                        ..Default::default()
                    }),
                    success: true,
                    ..attn_protocol::ChatSignInResultMessage::new()
                })
            });
        },
    );
    world.daemon.emit(attn_protocol::OutpostsUpdatedMessage {
        outposts: vec![attn_protocol::OutpostInfo {
            id: "outpost-1".into(),
            name: "studio".into(),
            destination: "studio:7777".into(),
            state: attn_protocol::OutpostState::Connected,
            reach: attn_protocol::OutpostReach::Reachable,
            state_since: "2026-11-30T12:00:00Z".into(),
            ..Default::default()
        }],
        ..attn_protocol::OutpostsUpdatedMessage::new()
    });
    world.settle();
    snap(&mut world, "settings-chat", dark);
    for (section, name) in [
        ("settings.chat.outpost-1", "settings-chat-outpost"),
        ("settings.chat.advanced.home", "settings-chat-advanced"),
    ] {
        world.gesture(|app| app.update(|_, tx| tx.scroll_into_view_in("settings.body", section)));
        snap(&mut world, name, dark);
    }
    world.gesture(|app| app.update(|_, tx| tx.scroll_to_bottom_instant("settings.body")));
    snap(&mut world, "settings-chat-bottom", dark);
    let row = "settings.chat.home.codex";
    world.gesture(|app| app.update(|_, tx| tx.scroll_into_view_in("settings.body", row)));
    click(&mut world, Target::key(format!("{row}.sign_in")));
    world.gesture(|app| app.update(|_, tx| tx.scroll_into_view_in("settings.body", row)));
    snap(&mut world, "settings-chat-signing-in", dark);
}

fn settings_agents_missing_hovered(dark: bool) {
    let mut world = settings_world(
        dark,
        "agents",
        "agents",
        &[("new_session_agent", "codex")],
        |_| {},
        |daemon| {
            let mut list = attn_testkit::built_in_harnesses();
            list[0].terminal.as_mut().unwrap().installation =
                attn_protocol::HarnessInstallation::Missing;
            daemon.set_harnesses(list);
        },
    );
    world.gesture(|app| {
        let claude = app
            .runtime
            .find("settings.default-agent.claude")
            .expect("the Claude option is laid out");
        app.move_to(claude);
    });
    world.advance(std::time::Duration::from_secs(2));
    snap(&mut world, "settings-agents-missing-hovered", dark);
}

fn shortcut_editor(dark: bool) {
    let mut world = with_document(dark);
    run(&mut world, Action::OpenShortcutEditor);
    snap(&mut world, "shortcut-editor", dark);
}

fn close_desktop(dark: bool) {
    let mut world = with_document(dark);
    run(
        &mut world,
        Action::CloseDesktop {
            desktop: DESKTOP.into(),
        },
    );
    snap(&mut world, "close-desktop", dark);
}

fn module_approves_pull_request(dark: bool) {
    module_acts_on_pull_request(dark, "pr.approve", "module-approve-pull-request");
}

fn module_acts_on_pull_request(dark: bool, action: &str, name: &str) {
    let tile = json!({
        "type": "tile", "tile_id": "m", "tile_kind": "module",
        "tile_params": json!({"module": "reviews", "screen": "main"}).to_string(),
    });
    let mut state = initial(dark, tile, Vec::new());
    state.prs = Some(vec![PR {
        id: "pr-77".into(),
        repo: "acme/web".into(),
        number: 77,
        title: "Ship home modules".into(),
        host: "github.com".into(),
        ..PR::default()
    }]);
    let mut world = start(scripted().state(state));
    let script = r#"
local attn = require("@attn/attn")
local ui = require("@rune/ui")
return { render = function()
    return ui.col({ key = "root", pad = 16 }, {
        ui.button({ key = "approve", label = "Approve it", onPress = function()
            attn.run("ACTION", { id = "pr-77" })
        end }),
    })
end }
"#;
    let script = script.replace("ACTION", action);
    let files = BTreeMap::from([("main.luau".to_owned(), script)]);
    let module = ModuleSourceEvent {
        built_in: None,
        ..built_in_screen("reviews", "main", files)
    };
    world.daemon.emit(module);
    world.settle();
    click(&mut world, Target::role("button").name("Approve it"));
    world.settle();
    snap(&mut world, name, dark);
}

/// The dialogs that ask whether to merge a pull request, cancel a wait, remove a bot or delete a board.
fn asks_before(dark: bool) {
    module_acts_on_pull_request(dark, "pr.merge", "ask-merge-pull-request");

    let mut waits = seeds();
    let wait = attn_protocol::SeedWaitView {
        note: "Merge once approved".into(),
        deadline: "2026-11-14T09:30:00Z".into(),
        set_at: "2026-11-13T09:00:00Z".into(),
        wakes: attn_protocol::SeedWaitWakes::Member,
        ..attn_protocol::SeedWaitView::default()
    };
    waits.push(Seed {
        claimed: true,
        wait: Some(wait),
        ..seed("s-held", "Merge the readiness check", "growing", None)
    });
    let mut world = garden_world(dark, waits);
    press(&mut world, Action::BoardOpen);
    click(&mut world, Target::role("button").name("Expand the garden"));
    click(&mut world, Target::key("garden.view.board"));
    click(&mut world, Target::key("garden.board.wait.cancel.s-held"));
    snap(&mut world, "ask-cancel-wait", dark);

    let mut world = iris_chat().with_details().open(dark);
    click(&mut world, Target::key("tile.details:tab.profile"));
    click(&mut world, Target::key("tile.details:remove-bot"));
    snap(&mut world, "ask-remove-bot", dark);

    let mut world = start(notebook_daemon(dark, Some(notebook_tile_on("index.md"))));
    let board = built_in_screen("draw", "board", BTreeMap::new());
    let kept = json!({
        "boards": { "plan": { "name": "Launch plan", "made": "2026-11-12T10:00:00Z" } },
        "pages": { "plan": { "plan/2": { "place": 1 }, "plan/3": { "place": 2 } } },
    });
    world.daemon.emit(attn_protocol::ModuleSourcesEvent {
        profile_id: ProfileID::new(PROFILE),
        modules: vec![attn_protocol::ModuleLoaded {
            built_in: board.built_in,
            commands: vec![attn_protocol::ModulePersonCommand {
                name: "open".into(),
                title: "Open a board".into(),
                screen: Some("board".into()),
                ..attn_protocol::ModulePersonCommand::default()
            }],
            data: serde_json::from_value(kept).expect("data by name"),
            files: board.files,
            module: board.module,
            screens: board.screens,
            title: board.title,
            ..attn_protocol::ModuleLoaded::default()
        }],
        ..attn_protocol::ModuleSourcesEvent::new()
    });
    world.settle();
    click(&mut world, Target::key("notebook.tile.n.fold.tree"));
    let row = Target::key("notebook.tile.n.board.plan");
    let [x, y, w, h] = world.screen().bounds(row).expect("the board is listed");
    world.gesture(|app| app.move_to((x + w / 2.0, y + h / 2.0)));
    click(&mut world, Target::key("notebook.tile.n.board.plan.delete"));
    snap(&mut world, "ask-delete-board", dark);
}

/// The dialogs that restart or reload Codex, and make or edit a bed.
fn asks_with_parts(dark: bool) {
    let mut world = popover_world(
        dark,
        |state| {
            let session = |id: &str| attn_protocol::SessionID::new(id);
            state.shared_codex = Some(SharedCodexState {
                running_version: Some("0.163.0".into()),
                installed_version: Some("0.163.0".into()),
                latest_version: Some("0.163.0".into()),
                stale_sessions: Some(vec![session("s0"), session("s2")]),
                ..SharedCodexState::default()
            });
        },
        |_| {},
    );
    click(&mut world, Target::role("button").name("Reload tiles"));
    snap(&mut world, "ask-reload-codex", dark);

    let on_the_beds = || {
        let mut world = garden_beds_world(dark);
        press(&mut world, Action::BoardOpen);
        click(&mut world, Target::role("button").name("Expand the garden"));
        world
    };
    let mut world = on_the_beds();
    click(&mut world, Target::key("garden.beds.add"));
    snap(&mut world, "ask-new-bed", dark);
    click(&mut world, Target::role("button").name("Save"));
    snap(&mut world, "ask-new-bed-refused", dark);

    let mut world = on_the_beds();
    let row = Target::key("garden.bed.b-rel001");
    let [x, y, w, h] = world.screen().bounds(row).expect("the bed is listed");
    world.gesture(|app| app.move_to((x + w / 2.0, y + h / 2.0)));
    click(&mut world, Target::key("garden.bed.b-rel001.edit"));
    snap(&mut world, "ask-edit-bed", dark);
    click(&mut world, Target::role("button").name("Save"));
    snap(&mut world, "ask-edit-bed-saving", dark);
}

/// A module's dialogs that ask for one value, and for several, after a refusal.
fn module_prompts(dark: bool) {
    let prompt = r#"attn.prompt({
        title = "Retry limit", text = "How often a failed job starts again.", yes = "Save",
        label = "Retries", type = "integer", min = 1, max = 10, required = true,
        hint = "From 1 to 10",
    })"#;
    let dialog = r#"attn.dialog({
        title = "New worktree", yes = "Create", buttons = { { key = "defaults", label = "Use defaults" } },
        body = {
            { id = "branch", k = "field", p = { label = "Branch", required = true } },
            { id = "memory", k = "field", p = { label = "Memory", type = "size", min = "1GB", placeholder = "No limit" } },
        },
    })"#;
    let parts = r#"attn.dialog({
        title = "Release 2.4", yes = "Release", buttons = { { key = "later", label = "Later" } },
        body = {
            { id = "about", k = "md", p = { text = "Two changes wait since **Tuesday**." } },
            { id = "facts", k = "facts", p = { rows = { { "Branch", "main" }, { "Tests", "Passed" } } } },
            { id = "changes", k = "items", p = { label = "Changes", rows = {
                { "Retry a failed upload", "Gives up after three tries." }, { "Sort the list by date" } } } },
            { id = "to", k = "choice", p = { label = "Release to", options = { "Testers", "Everyone" } } },
            { id = "tell", k = "check", p = { label = "Tell the channel" } },
            { id = "note", k = "field", p = { label = "Release note", lines = 3 } },
        },
        check = function() return "Write a release note first." end,
    })"#;
    for (name, asks, typed) in [
        ("module-prompt-refused", prompt, "12"),
        ("module-dialog-fields-refused", dialog, ""),
        ("module-dialog-parts-refused", parts, "2"),
    ] {
        let tile = json!({
            "type": "tile", "tile_id": "m", "tile_kind": "module",
            "tile_params": json!({"module": "jobs", "screen": "main"}).to_string(),
        });
        let mut world = start(scripted().state(initial(dark, tile, Vec::new())));
        let script = format!(
            "local attn = require(\"@attn/attn\")\nlocal ui = require(\"@rune/ui\")\n\
             return {{ render = function() return ui.col({{ key = \"root\", pad = 16 }}, {{\n\
             ui.button({{ key = \"ask\", label = \"Ask\", onPress = function() {asks} end }}),\n\
             }}) end }}"
        );
        let files = BTreeMap::from([("main.luau".to_owned(), script)]);
        world.daemon.emit(ModuleSourceEvent {
            built_in: None,
            ..built_in_screen("jobs", "main", files)
        });
        world.settle();
        click(&mut world, Target::role("button").name("Ask"));
        world.gesture(|app| app.type_text(typed));
        click(&mut world, Target::key("tile.dialog:yes"));
        snap(&mut world, name, dark);
    }
}

fn machines_limit_of_an_agent(dark: bool) {
    let mut world = machines_world(dark, machines_typical(), None, Recorded::Hour, |_| {});
    world.daemon.on("machine_processes", |r: &Request| {
        let host = r["host"].as_str().unwrap_or_default();
        let mut answer = machine_processes(host, r["filter"].as_str());
        let groups = answer["processes"]["groups"].as_array_mut();
        for group in groups.expect("the machine lists groups") {
            if group["owner"]["id"].is_string() {
                group["owner"]["memory_limit"] = json!(48_000_000_000_i64);
            }
        }
        answer["processes"]["memory_limits"] = json!({
            "agent": 48_000_000_000_i64, "shared": 57_600_000_000_i64, "memory": 64_000_000_000_i64,
        });
        answer
    });
    click(&mut world, Target::key("machines.card.oma"));
    world.advance(std::time::Duration::from_secs(2));
    let agent = "machines.group.oma.session-frames";
    click(&mut world, Target::key(agent));
    snap(&mut world, "machines-agent-details", dark);
    click(
        &mut world,
        Target::key(format!("{agent}.details.set-limit")),
    );
    snap(&mut world, "machines-memory-limit", dark);
    world.daemon.on("set_session_memory_limit", |r: &Request| {
        json!({
            "event": "session_memory_limit_result", "request_id": r["request_id"], "success": false,
            "error": "90 GB is more than the 57.6 GB that all agents on that machine may use together",
        })
    });
    world.gesture(|app| app.type_text("90GB"));
    tap(&mut world, Key::Enter);
    snap(&mut world, "machines-memory-limit-refused", dark);
}

fn palette(dark: bool) {
    let mut world = with_document(dark);
    press(&mut world, Action::UiCommandPalette);
    snap(&mut world, "palette", dark);
}

fn palette_no_match(dark: bool) {
    let mut world = with_document(dark);
    press(&mut world, Action::UiCommandPalette);
    world.gesture(|app| app.type_text("nothing matches this"));
    snap(&mut world, "palette-no-match", dark);
}

/// The rows of three modules in the palette, and the questions some of them ask.
fn module_rows(dark: bool) {
    let asks = |words: &str, arg: &str, optional: bool, list: Option<ModuleItemList>| {
        Some(ModuleAsk {
            words: words.into(),
            arg: arg.into(),
            optional,
            list,
        })
    };
    let command = |name: &str, title: &str, description: &str, icon: &str| ModulePersonCommand {
        name: name.into(),
        title: title.into(),
        description: Some(description.into()),
        icon: Some(icon.into()),
        ..ModulePersonCommand::default()
    };
    let listed = |data: &str| {
        Some(ModuleItemList {
            data: data.into(),
            title: "name".into(),
            newest: Some("used".into()),
        })
    };
    let loaded = |module: &str,
                  title: &str,
                  screen: &str,
                  commands: Vec<ModulePersonCommand>,
                  data: Value| {
        let blank = "return { render = function() end }".to_owned();
        let files = BTreeMap::from([(format!("{screen}.luau"), blank)]);
        let mut loaded = message(ModuleSourceEvent {
            title: title.into(),
            version: 1,
            commands,
            ..built_in_screen(module, screen, files)
        });
        loaded["built_in"] = json!(false);
        loaded["data"] = data;
        loaded["programs"] = json!([]);
        loaded
    };
    let modules = [
        loaded(
            "quick-notes",
            "Quick notes",
            "notes",
            vec![
                ModulePersonCommand {
                    screen: Some("notes".into()),
                    ..command(
                        "open",
                        "Open quick notes",
                        "Everything you wrote down, newest first",
                        "notebook",
                    )
                },
                ModulePersonCommand {
                    data: Some("notes".into()),
                    ask: asks("Write a note", "text", false, None),
                    ..command(
                        "add",
                        "Add a quick note",
                        "Write it here without opening a tile",
                        "pencil",
                    )
                },
            ],
            json!({}),
        ),
        loaded(
            "ascii",
            "ASCII art",
            "canvas",
            vec![
                ModulePersonCommand {
                    screen: Some("canvas".into()),
                    ask: asks("Find a drawing", "drawing", false, listed("drawings")),
                    new: Some("new".into()),
                    ..command(
                        "open",
                        "Open a drawing",
                        "Your ASCII drawings, the last one opened first",
                        "pencil",
                    )
                },
                ModulePersonCommand {
                    screen: Some("canvas".into()),
                    ask: asks("Drawing name", "name", true, None),
                    ..command("new", "New drawing", "An empty ASCII canvas", "pencil")
                },
            ],
            json!({"drawings": {
                "whale": {"name": "Whale", "used": "2026-11-12T03:00:00Z"},
                "banner": {"name": "Release banner", "used": "2026-11-09T07:00:00Z"},
                "cat": {"name": "Sleeping cat", "used": "2026-10-24T10:00:00Z"}}}),
        ),
        loaded("pomodoro", "Pomodoro", "timer", Vec::new(), json!({})),
    ];
    let open = |query: &str| {
        let mut world = with_document(dark);
        world
            .daemon
            .emit(json!({"event": "module_sources", "profile_id": PROFILE, "modules": modules}));
        world.settle();
        press(&mut world, Action::UiCommandPalette);
        world.gesture(|app| app.type_text(query));
        world.settle();
        world
    };
    for (query, name) in [
        ("quick", "quick-notes"),
        ("ascii", "ascii"),
        ("pomo", "nothing-declared"),
    ] {
        snap(&mut open(query), &format!("palette-module-{name}"), dark);
    }
    for (query, typed, name) in [
        ("add a quick", "Buy milk before Friday", "text"),
        ("open a drawing", "", "item"),
        ("open a drawing", "whale", "item-typed"),
    ] {
        let mut world = open(query);
        world.gesture(|app| app.press("enter"));
        world.gesture(|app| app.type_text(typed));
        world.settle();
        snap(&mut world, &format!("palette-asks-{name}"), dark);
    }
}

fn opener(dark: bool) {
    let mut world = with_document_and(dark, |daemon| {
        daemon.on("recent_files", |r: &Request| {
            let recent = |path: &str, at: &str| FileActivity {
                path: path.into(),
                last_at: at.into(),
                count: 1,
                source: "open".into(),
                ..FileActivity::default()
            };
            message(RecentFilesResultMessage {
                request_id: r["request_id"].as_str().unwrap_or_default().into(),
                success: true,
                files: vec![
                    recent("/repo/plan.md", "2026-07-24T10:00:00Z"),
                    recent("/repo/docs/colors.md", "2026-07-23T10:00:00Z"),
                ],
                ..RecentFilesResultMessage::new()
            })
        });
        daemon.on("fs_index", |r: &Request| {
            message(FsIndexResultMessage {
                request_id: r["request_id"].as_str().unwrap_or_default().into(),
                success: true,
                root: r["root"].as_str().unwrap_or_default().into(),
                files: ["README.md", "docs/colors.md", "docs/themes.md", "plan.md"]
                    .map(str::to_owned)
                    .to_vec(),
                ..FsIndexResultMessage::new()
            })
        });
    });
    press(&mut world, Action::FileOpen);
    snap(&mut world, "opener", dark);
}

fn opener_outposts(dark: bool, scoped: bool) {
    let outpost = |id: &str, name: &str, state: &str, reach: &str| OutpostInfo {
        id: id.into(),
        name: name.into(),
        destination: format!("{name}:2200"),
        state: attn_protocol::OutpostState::from_wire(state),
        reach: attn_protocol::OutpostReach::from_wire(reach),
        state_since: "2026-11-13T08:00:00Z".into(),
        ..OutpostInfo::default()
    };
    let mut world = popover_world(
        dark,
        |state| {
            state.outposts = Some(vec![
                outpost("outpost-ai", "ai-sandbox", "connected", "reachable"),
                outpost("outpost-field", "field-lab", "lost", "unreachable"),
            ]);
        },
        |daemon| {
            daemon.on("recent_files", |r: &Request| {
                let recent =
                    |path: &str, at: &str, source: &str, host: Option<&str>| FileActivity {
                        path: path.into(),
                        last_at: at.into(),
                        count: 1,
                        source: source.into(),
                        host: host.map(str::to_owned),
                        ..FileActivity::default()
                    };
                message(RecentFilesResultMessage {
                    request_id: r["request_id"].as_str().unwrap_or_default().into(),
                    success: true,
                    files: vec![
                        recent(
                            "/home/me/shop/docs/checkout.md",
                            "2026-11-12T08:56:00Z",
                            "edited",
                            Some("outpost-ai"),
                        ),
                        recent("/repo/plan.md", "2026-11-12T06:40:00Z", "open", None),
                        recent(
                            "/home/me/sensor-data/README.md",
                            "2026-11-11T16:00:00Z",
                            "open",
                            Some("outpost-field"),
                        ),
                        recent(
                            "/home/me/shop/notes/launch.md",
                            "2026-11-10T09:00:00Z",
                            "open",
                            Some("outpost-ai"),
                        ),
                        recent(
                            "/repo/docs/colors.md",
                            "2026-11-09T12:00:00Z",
                            "edited",
                            None,
                        ),
                    ],
                    ..RecentFilesResultMessage::new()
                })
            });
        },
    );
    press(&mut world, Action::FileOpen);
    if scoped {
        world.gesture(|app| app.press("shift+tab"));
        world.gesture(|app| app.press("shift+tab"));
    }
    let name = if scoped {
        "opener-outpost-scope"
    } else {
        "opener-outposts"
    };
    snap(&mut world, name, dark);
}

fn context_cap(dark: bool) {
    let mut world = with_document(dark);
    press(&mut world, Action::UiCommandPalette);
    world.gesture(|app| app.type_text("context window"));
    tap(&mut world, Key::Enter);
    snap(&mut world, "context-cap", dark);
}

fn sender_pairing(dark: bool) {
    let refuse = |daemon: &Daemon| {
        daemon.on("sender_pair_decide", |_: &Request| {
            message(attn_protocol::SenderPairDecideResultMessage {
                success: false,
                error: Some(
                    "profile \"Work\" already has a sender named \"engineering-observability-staging-deploy-bot\"; revoke it from Clients, then allow again"
                        .into(),
                ),
                ..attn_protocol::SenderPairDecideResultMessage::new()
            })
        });
    };
    let ask = |world: &mut World| {
        world.daemon.emit(attn_protocol::SendersUpdatedMessage {
            request: Some(attn_protocol::SenderPairingRequest {
                id: "pair-1".into(),
                name: "engineering-observability-staging-deploy-bot".into(),
                kind: None,
                code: "4821".into(),
                requested_at: "2026-11-12T09:00:00Z".into(),
            }),
            ..attn_protocol::SendersUpdatedMessage::new()
        });
        world.settle();
    };
    let mut world = popover_world(dark, |_| {}, refuse);
    ask(&mut world);
    snap(&mut world, "sender-pairing", dark);

    let mut world = popover_world(
        dark,
        |state| {
            if let Some(settings) = state.settings.as_mut() {
                settings.insert("uiScale".into(), SMALLEST_TEXT.into());
            }
        },
        refuse,
    );
    world.resize((800.0, 600.0));
    ask(&mut world);
    click(&mut world, Target::key("sender-pairing.allow"));
    snap(&mut world, "sender-pairing-smallest-refused", dark);
}

const MESSAGE: &str = "The cache keeps every row it reads until the window closes.";
const KNOWN_SEED: &str = "s-7k3f9m";

fn terminal_overlays(dark: bool) {
    let mut state = initial(
        dark,
        document_tile("m", "/repo/plan.md"),
        vec![seed(
            KNOWN_SEED,
            "A seed the terminal names",
            "planted",
            None,
        )],
    );
    if let Some(sessions) = state.sessions.as_mut() {
        sessions[0].id = attn_protocol::SessionID::new("s0");
    }
    let daemon = scripted().state(state);
    daemon.on("session_messages_get", |_: &Request| {
        message(SessionMessagesGetResultMessage {
            session_id: attn_protocol::SessionID::new("s0"),
            success: true,
            status: attn_protocol::SessionMessageWindowStatus::Ready,
            messages: vec![SessionMessage {
                key: "m1".into(),
                markdown: MESSAGE.into(),
            }],
            ..SessionMessagesGetResultMessage::new()
        })
    });
    daemon.on("draft_save", |r: &Request| {
        message(DraftSaveResultMessage {
            success: true,
            generation: r["draft"]["generation"].as_i64().unwrap(),
            ..DraftSaveResultMessage::new()
        })
    });
    let mut world = start(daemon);
    deliver(&mut world, "/repo/plan.md", DOCUMENT, None);
    write(
        &mut world,
        &format!(
            "{MESSAGE}\r\nsee {KNOWN_SEED} for the plan\r\n\x1b]133;A\x07$ \x1b]133;B\x07make test\r\n\x1b]133;C\x07ok apple pie\r\nall apple tests pass\r\n\x1b]133;D;0\x07\x1b]133;A\x07$ "
        ),
    );
    drag(&mut world, None, (5, 4), (5, 4));
    drag(&mut world, Some(alt()), (4, 0), (20, 0));
    world.gesture(|app| {
        app.press(if attn_testkit::mac() {
            "mod+f"
        } else {
            "mod+shift+f"
        })
    });
    world.gesture(|app| app.type_text("apple"));
    let overlays = world.terminal_view("r-a").expect("terminal a is drawn")["overlays"].clone();
    let scheme = SCHEME.with_borrow(Clone::clone);
    let colors = attn_ui::colors::scheme_for(scheme.as_deref())
        .colors(dark)
        .terminal;
    for color in
        [colors.annotation, colors.seed, colors.block, colors.find].map(attn_ui::colors::to_hex)
    {
        let shown = overlays
            .as_array()
            .is_some_and(|all| all.iter().any(|o| o["color"] == color));
        assert!(shown, "terminal a shows no {color} overlay: {overlays}");
    }
    snap(&mut world, "terminal-overlays", dark);
    world.gesture(|app| app.click(Target::key("terminal.r-a.annotation.more")));
    snap(&mut world, "terminal-annotation-labels", dark);
    world.gesture(|app| app.click(Target::key("terminal.r-a.annotation.more")));
    world.gesture(|app| app.click(Target::key("terminal.r-a.annotation.write")));
    snap(&mut world, "terminal-annotation-comment", dark);
}

fn tile_notices(dark: bool) {
    let mut world = popover_world(
        dark,
        |state| {
            let first = first_session(state);
            first.conversation_shared_with = Some(vec![attn_protocol::SessionID::new("s1")]);
            first.terminal_build_stale = Some(true);
            first.host = Some("studio".into());
            state.outposts = Some(vec![OutpostInfo {
                reach: attn_protocol::OutpostReach::Connecting,
                ..outpost("studio", HOME_BUILD, None, None)
            }]);
        },
        |_| {},
    );
    snap(&mut world, "tile-notices", dark);
}

fn document_world(dark: bool, daemon: impl FnOnce(&Daemon)) -> World {
    let scripted = scripted().state(initial(
        dark,
        document_tile("m", "/repo/plan.md"),
        Vec::new(),
    ));
    daemon(&scripted);
    start(scripted)
}

fn daemon_reconnecting(dark: bool) {
    let mut world = document_world(dark, |_| {});
    world.daemon.refuse_connections(true);
    world.daemon.disconnect();
    world.settle();
    snap(&mut world, "daemon-reconnecting", dark);
}

fn daemon_start_failed(dark: bool) {
    let mut world = document_world(dark, |_| {});
    world.daemon.fail_starts(Some(
        "no attnd beside /Applications/attn.app/Contents/MacOS/attn-app",
    ));
    world.daemon.stop();
    world.settle();
    world.advance(std::time::Duration::from_millis(1000));
    snap(&mut world, "daemon-start-failed", dark);
}

fn daemon_unresponsive(dark: bool) -> World {
    let mut world = document_world(dark, |_| {});
    world.daemon.fail_starts(Some(
        "/home/user/.local/share/attn-ensure-paused/bin/attnd daemon ensure failed (exit status: 1): daemon ensure error: daemon pid 2875852 did not answer health (health_timeout=15s); left running; retry, or restart with `ATTN_INSTANCE=ensure-paused attn daemon stop` then `ATTN_INSTANCE=ensure-paused attn daemon ensure` in the same environment: Get \"http://127.0.0.1:41597/health\": context deadline exceeded (Client.Timeout exceeded while awaiting headers)",
    ));
    world.daemon.stop();
    world.settle();
    world.advance(std::time::Duration::from_millis(1000));
    snap(&mut world, "daemon-unresponsive", dark);
    world
}

fn daemon_unresponsive_details(dark: bool) {
    let mut world = daemon_unresponsive(dark);
    if world
        .screen()
        .find(Target::key("connection.details"))
        .is_none()
    {
        return;
    }
    click(&mut world, Target::key("connection.details"));
    snap(&mut world, "daemon-unresponsive-details", dark);
}

fn daemon_refused(dark: bool) {
    let state = InitialStateMessage {
        protocol_version: Some("0ld".into()),
        ..initial(dark, document_tile("m", "/repo/plan.md"), Vec::new())
    };
    let mut world = World::start_sized(scripted().state(state), window());
    snap(&mut world, "daemon-refused", dark);
}

fn home_unreachable(dark: bool) {
    let daemon = scripted();
    daemon.on("client_hello", |_| {
        json!({
            "event": "home_unreachable", "home": "oma", "state": "dialing",
            "reason": "ssh: connect to host oma port 22: No route to host",
        })
    });
    let mut world = World::start_sized(daemon, window());
    snap(&mut world, "home-unreachable", dark);
}

fn home_refused_build(dark: bool) {
    let home = scripted();
    home.on("client_hello", |_| {
        json!({
            "event": "home_unreachable", "home": "oma", "state": "refused", "refusal": "build",
            "reason": "laptop runs build 0.16.1; oma runs 0.16.0",
        })
    });
    let mut initial: InitialStateMessage = serde_json::from_value(json!({
        "event": "initial_state",
        "protocol_version": attn_protocol::PROTOCOL_VERSION,
        "daemon_instance_id": "laptop-daemon",
        "update_run": {
            "id": "h1", "install_kind": "home", "phase": "failed", "log_path": "/tmp/h1.log",
            "target_build": "0.16.1 (source git:a25a05a, protocol e4f7a94)",
            "requesters": [], "outposts": [
                {"id": "home", "name": "oma", "role": "home", "state": "done", "build": "0.16.0 (source git:9f0c1e2, protocol 77b0d3a)"},
                {"id": "laptop-id", "name": "laptop", "role": "app_machine", "state": "skipped",
                 "build": "0.16.1 (source git:a25a05a, protocol e4f7a94)", "detail": "oma runs another build", "action": "Update"},
            ],
        },
    }))
    .expect("an initial state");
    initial.sessions = Some(vec![attn_protocol::Session {
        id: attn_protocol::SessionID::new("here"),
        label: "here".into(),
        agent: "shell".into(),
        state: attn_protocol::SessionState::Idle,
        directory: "/tmp/here".into(),
        profile_id: ProfileID::new("work"),
        ..attn_protocol::Session::default()
    }]);
    initial.terminal_bindings = Some(vec![attn_protocol::TerminalBinding {
        ask_id: None,
        move_check: None,
        chat_sign_in: None,
        session_id: attn_protocol::SessionID::new("here"),
        terminal_id: attn_protocol::TerminalID::new("rl"),
    }]);
    let machine = Daemon::of_this_machine(&home).state(initial);
    let dir = tempfile::tempdir().expect("a folder for the app's data");
    drop(World::start_with_data_dir(
        scripted().state(InitialStateMessage {
            protocol_version: Some(attn_protocol::PROTOCOL_VERSION.into()),
            selected_profile_id: Some(ProfileID::new("work")),
            profiles: Some(vec![attn_protocol::Profile {
                id: ProfileID::new("work"),
                name: "Work".into(),
                ..attn_protocol::Profile::default()
            }]),
            ..InitialStateMessage::new()
        }),
        dir.path().to_path_buf(),
    ));
    let mut world = World::start_relaying_in(
        home.relaying_to("laptop-id", "oma"),
        machine,
        window(),
        dir.path().to_path_buf(),
    );
    snap(&mut world, "home-refused-build", dark);
}

fn remote_home_desktop(dark: bool) {
    let daemon = scripted().relaying_to("mac", "oma").state(initial(
        dark,
        document_tile("m", "/repo/plan.md"),
        seeds(),
    ));
    daemon.on("get_command_usage", |r: &Request| {
        message(GetCommandUsageResultMessage {
            request_id: r["request_id"].as_str().unwrap_or_default().into(),
            profile_id: ProfileID::new(r["profile_id"].as_str().unwrap_or_default()),
            success: true,
            ..GetCommandUsageResultMessage::new()
        })
    });
    let mut world = start(daemon);
    deliver(&mut world, "/repo/plan.md", DOCUMENT, None);
    press(&mut world, Action::UiCommandPalette);
    world.gesture(|app| app.type_text("open in editor"));
    world.settle();
    tap(&mut world, Key::Enter);
    world.settle();
    snap(&mut world, "remote-home-desktop", dark);
}

fn remote_home_folder_chooser(dark: bool) {
    let daemon = scripted().relaying_to("mac", "oma").state(initial(
        dark,
        document_tile("m", "/repo/plan.md"),
        seeds(),
    ));
    daemon
        .on("get_recent_locations", |_: &Request| {
            message(RecentLocationsResultMessage {
                success: true,
                home_path: Some("/home/me".into()),
                ..RecentLocationsResultMessage::new()
            })
        })
        .on("browse_directory", |r: &Request| {
            let input = r["input_path"].as_str().unwrap_or_default().to_owned();
            message(BrowseDirectoryResultMessage {
                success: true,
                input_path: input,
                home_path: Some("/home/me".into()),
                directory: "/home/me".into(),
                entries: ["attn-notebook", "code", "projects", "scratch"]
                    .iter()
                    .map(|name| DirectoryEntry {
                        name: (*name).into(),
                        path: format!("/home/me/{name}"),
                        is_dir: true,
                        is_repo: Some(false),
                    })
                    .collect(),
                ..BrowseDirectoryResultMessage::new()
            })
        });
    let mut world = start(daemon);
    press(&mut world, Action::UiOpenSettings);
    click(&mut world, Target::key("settings.nav.desktop"));
    click(
        &mut world,
        Target::key("settings.browse.projects_directory"),
    );
    snap(&mut world, "remote-home-folder-chooser", dark);
}

fn notice_failed(dark: bool) {
    let mut world = with_document_and(dark, |daemon| {
        daemon.on("desktop_create", |r: &Request| {
            json!({
                "event": "profile_action_result",
                "request_id": r["request_id"],
                "action": "desktop_create",
                "success": false,
                "error": "no room",
            })
        });
    });
    press(&mut world, Action::UiCommandPalette);
    world.gesture(|app| app.type_text("new desktop"));
    world.settle();
    tap(&mut world, Key::Enter);
    world.settle();
    snap(&mut world, "notice-failed", dark);
}

fn leader(dark: bool) {
    let palette = match Keymap::from_setting(None, attn_testkit::platform())
        .binding(&Action::UiCommandPalette)
    {
        Some(Binding::Chord(chord)) => key_event(&chord),
        other => panic!("the palette has no single chord: {other:?}"),
    };
    let key = match &palette.key {
        Key::Command(c) => c.to_string(),
        Key::Text(t) => t.clone(),
        other => panic!("no stored key for {other:?}"),
    };
    let leads = json!({
        "key": key,
        "meta": true,
        "alt": palette.mods.alt,
        "shift": palette.mods.shift,
    });
    let config = json!({
        "version": 1,
        "overrides": {"ui.showShortcuts": {"leader": leads, "then": {"key": "j"}}},
        "dock": {"collapsed": false, "items": []},
    });
    let mut state = initial(dark, document_tile("m", "/repo/plan.md"), Vec::new());
    state
        .settings
        .get_or_insert_with(BTreeMap::new)
        .insert("keybindings_config".into(), config.to_string());
    let mut world = start(scripted().state(state));
    world.gesture(|app| app.key(palette.clone()));
    snap(&mut world, "leader", dark);
}

fn callout(dark: bool) {
    let mut world = document_world(dark, |_| {});
    world.daemon.emit(CalloutShowRequestMessage {
        request_id: "c1".into(),
        profile_id: ProfileID::new(PROFILE),
        from: "Fern".into(),
        steps: vec![
            CalloutStep {
                anchor: attn_protocol::CalloutAnchor::Sidebar,
                text: "Your agents wait here, the ones that need you first.".into(),
                ..CalloutStep::default()
            },
            CalloutStep {
                anchor: attn_protocol::CalloutAnchor::Garden,
                text: "The garden holds the work they tend.".into(),
                ..CalloutStep::default()
            },
        ],
        ..CalloutShowRequestMessage::new()
    });
    world.settle();
    snap(&mut world, "callout", dark);
}

fn terminal_filter(dark: bool) {
    let mut world = plain(dark);
    let output: String = (1..=40)
        .map(|n| format!("test desktop::view::tile_{n} ... ok\r\n"))
        .collect();
    write(
        &mut world,
        &format!(
            "\x1b]133;A\x07$ \x1b]133;B\x07cargo test\r\n\x1b]133;C\x07{output}\x1b]133;D;0\x07\x1b]133;A\x07$ "
        ),
    );
    let at = cell(&world, 1, 2);
    world.gesture(|app| {
        app.runtime.pointer_move(at.0, at.1);
        app.runtime
            .button_down(at.0, at.1, rune::PointerButton::Secondary);
        app.runtime
            .button_up(at.0, at.1, rune::PointerButton::Secondary);
    });
    world.gesture(|app| app.runtime.resolve_popup(Some("filter-block")).unwrap());
    world.gesture(|app| app.type_text("tile_1"));
    snap(&mut world, "terminal-filter", dark);
}

fn alt() -> rune::Mods {
    rune::Mods {
        alt: true,
        ..rune::Mods::default()
    }
}

fn drag(world: &mut World, mods: Option<rune::Mods>, from: (u16, u16), to: (u16, u16)) {
    let (a, b) = (cell(world, from.0, from.1), cell(world, to.0, to.1));
    if let Some(mods) = mods {
        world.gesture(|app| app.hold(mods));
    }
    world.gesture(|app| {
        app.runtime.pointer_down(a.0, a.1);
        app.runtime.pointer_move(b.0, b.1);
        app.runtime.pointer_up(b.0, b.1);
    });
    world.gesture(|app| app.hold(rune::Mods::default()));
}

fn tile_window(dark: bool) {
    let mut state = tended_agent(dark);
    let mut popped = pane("a");
    popped["window"] = json!({"x": 10.0, "y": 20.0, "width": 600.0, "height": 868.0});
    if let Some(desktop) = state.desktops.iter_mut().flatten().next() {
        desktop.tree_json = row(vec![popped, document_tile("m", "/repo/plan.md")]).to_string();
    }
    let mut world = start(scripted().state(state));
    deliver(&mut world, "/repo/plan.md", DOCUMENT, None);
    write(&mut world, BOXES);
    snap_tile_window(&mut world, "tile-window", dark);
}

const SHOP: &str = "/home/me/projects/shop";

/// The folder of the worktree the tour's launch tiles start in.
const LAUNCH_WORKTREE: &str = "/home/me/projects/shop--brisk-heron";

fn launch_step(kind: &str, label: &str, state: &str, started: &str, finished: &str) -> LaunchStep {
    LaunchStep {
        kind: attn_protocol::LaunchStepKind::from_wire(kind),
        label: label.into(),
        state: attn_protocol::LaunchStepState::from_wire(state),
        started_at: (!started.is_empty()).then(|| started.into()),
        finished_at: (!finished.is_empty()).then(|| finished.into()),
        ..LaunchStep::default()
    }
}

fn worktree_launch(worktree: &str, hook: &str, error: Option<&str>) -> SessionLaunch {
    let (hook_started, hook_finished) = match hook {
        "running" => ("2026-11-12T08:59:57Z", ""),
        "pending" => ("", ""),
        _ => ("2026-11-12T08:59:57Z", "2026-11-12T08:59:59.400Z"),
    };
    let made = if worktree == "running" {
        "running"
    } else {
        "done"
    };
    let hook = if made == "running" { "pending" } else { hook };
    let (hook_started, hook_finished) = if hook == "pending" {
        ("", "")
    } else {
        (hook_started, hook_finished)
    };
    SessionLaunch {
        steps: vec![
            launch_step(
                "harness",
                "Check Claude Code",
                "done",
                "2026-11-12T08:59:55Z",
                "2026-11-12T08:59:55.040Z",
            ),
            launch_step(
                "repository",
                "Read shop",
                "done",
                "2026-11-12T08:59:55.040Z",
                "2026-11-12T08:59:55.160Z",
            ),
            launch_step(
                "worktree",
                "Create worktree brisk-heron from main",
                made,
                "2026-11-12T08:59:55.160Z",
                if made == "done" {
                    "2026-11-12T08:59:56Z"
                } else {
                    ""
                },
            ),
            LaunchStep {
                error: error.map(Into::into),
                ..launch_step(
                    "worktree_hook",
                    "Run deps after creating the worktree",
                    hook,
                    hook_started,
                    hook_finished,
                )
            },
            launch_step("terminal", "Start Claude Code", "pending", "", ""),
        ],
        made_worktree: (made == "done").then(|| LAUNCH_WORKTREE.into()),
        ..SessionLaunch::default()
    }
}

const NPM_ERROR: &str = "deps: npm install exited with status 1: npm ERR! code E401 Unable to authenticate, need: Bearer authorization";

const NPM_LOG: &str = "deps: npm install exited with status 1
npm ERR! code E401
npm ERR! Unable to authenticate, need: Bearer authorization_uri=https://npm.pkg.github.com/login, Basic realm=\"GitHub Package Registry\"
npm ERR! While fetching @shop/design-tokens@^4.2.0 from https://npm.pkg.github.com/@shop%2fdesign-tokens
npm ERR! The token in /home/me/.npmrc for //npm.pkg.github.com/ has expired or lacks the read:packages scope.
npm ERR!
npm ERR! To log in again, run:
npm ERR!   npm login --scope=@shop --auth-type=legacy --registry=https://npm.pkg.github.com
npm ERR!
npm ERR! A complete log of this run can be found in:
npm ERR!     /home/me/.npm/_logs/2026-11-12T08_59_57_412Z-debug-0.log
deps: the worktree's node_modules was left half installed";

fn launch_tile(
    dark: bool,
    name: &str,
    launch: SessionLaunch,
    beside: Option<Session>,
    edit: impl FnOnce(&mut InitialStateMessage),
) {
    let running = launch
        .steps
        .iter()
        .any(|s| s.state == attn_protocol::LaunchStepState::Running);
    let mut state = initial(dark, pane("b"), Vec::new());
    let first = first_session(&mut state);
    first.label = "shop--brisk-heron".into();
    first.directory = LAUNCH_WORKTREE.into();
    first.state = attn_protocol::SessionState::Launching;
    first.launch = Some(launch);
    let mut panes = vec![agent_pane(DESKTOP, "a", "s0")];
    let tree = match beside {
        Some(other) => {
            panes.push(agent_pane(DESKTOP, "b", other.id.as_str()));
            state
                .sessions
                .as_mut()
                .expect("the tour's sessions")
                .push(other);
            row(vec![pane("a"), pane("b")])
        }
        None => pane("a"),
    };
    state.desktops.as_mut().expect("the tour's desktops")[0] = desktop(DESKTOP, "1", tree, panes);
    edit(&mut state);
    let mut world = start(scripted().state(state));
    if running {
        world.advance(std::time::Duration::from_millis(1100));
    }
    snap(&mut world, name, dark);
}

fn worktree_shell() -> Session {
    Session {
        id: attn_protocol::SessionID::new("s9"),
        label: "shell".into(),
        agent: "shell".into(),
        state: attn_protocol::SessionState::Idle,
        directory: LAUNCH_WORKTREE.into(),
        profile_id: ProfileID::new(PROFILE),
        ..Session::default()
    }
}

fn launch_tiles(dark: bool) {
    launch_tile(
        dark,
        "launch-tile-running",
        worktree_launch("done", "running", None),
        None,
        |_| {},
    );
    launch_tile(
        dark,
        "launch-tile-failed",
        worktree_launch("done", "failed", Some(NPM_ERROR)),
        None,
        |_| {},
    );
    launch_tile(
        dark,
        "launch-tile-failed-kept",
        worktree_launch("done", "failed", Some(NPM_ERROR)),
        Some(worktree_shell()),
        |_| {},
    );
    launch_tile(
        dark,
        "launch-tile-failed-split",
        worktree_launch("done", "failed", Some(NPM_ERROR)),
        Some(session("s9", "working")),
        |_| {},
    );
    launch_tile(
        dark,
        "launch-tile-failed-long",
        worktree_launch("done", "failed", Some(NPM_LOG)),
        None,
        |_| {},
    );
    let harness = SessionLaunch {
        steps: vec![
            LaunchStep {
                error: Some("Claude Code is not installed on this machine: no claude on PATH (/usr/local/bin:/usr/bin:/bin)".into()),
                ..launch_step("harness", "Check Claude Code", "failed", "2026-11-12T08:59:59Z", "2026-11-12T08:59:59.030Z")
            },
            launch_step("terminal", "Start Claude Code", "pending", "", ""),
        ],
        ..SessionLaunch::default()
    };
    launch_tile(dark, "launch-tile-failed-harness", harness, None, |state| {
        first_session(state).directory = "/home/me/projects/shop".into();
        first_session(state).label = "shop".into();
    });
    let mut outpost_launch = worktree_launch("running", "pending", None);
    outpost_launch.made_worktree = None;
    for step in &mut outpost_launch.steps[1..3] {
        step.label = format!("{} on ai-sandbox", step.label);
    }
    launch_tile(dark, "launch-tile-outpost", outpost_launch, None, |state| {
        first_session(state).host = Some("ai-sandbox".into());
        state.outposts = Some(vec![OutpostInfo {
            reach: attn_protocol::OutpostReach::Connecting,
            ..outpost("ai-sandbox", HOME_BUILD, None, None)
        }]);
    });
}

fn launcher_daemon(dark: bool, empty: bool) -> Daemon {
    launcher_serving(launcher_state(dark, empty))
}

fn launcher_state(dark: bool, empty: bool) -> InitialStateMessage {
    let mut state = initial(dark, document_tile("m", "/repo/plan.md"), vec![]);
    if let Some(desktops) = state.desktops.as_mut() {
        desktops[0].tree_json = pane("a").to_string();
        if empty {
            desktops[0].tree_json.clear();
            desktops[0].panes.clear();
            desktops[0].active_pane_id.clear();
        }
    }
    if let Some(settings) = state.settings.as_mut() {
        for (key, value) in [
            ("new_session_agent", "claude"),
            ("projects_directory", "/home/me/projects"),
            (
                "new_session_destination_local_/home/me/projects/shop",
                "main_repo",
            ),
        ] {
            settings.insert(key.into(), value.into());
        }
    }
    state
}

/// The home's answer to repositories_read: the shop repository, cloned on each of `machines`, given
/// as id, name and reach.
fn shop_cloned_on(machines: &[(&str, &str, &str)]) -> Value {
    message(RepositoriesReadResultMessage {
        success: true,
        repositories: vec![Repository {
            identity: "github.com/acme/shop".into(),
            name: "shop".into(),
            last_used: Some("2026-11-13T08:00:00Z".into()),
            pinned_to: None,
            places: machines
                .iter()
                .map(|(machine, name, reach)| RepositoryPlace {
                    machine: (*machine).into(),
                    name: (*name).into(),
                    reach: attn_protocol::MachineReach::from_wire(*reach),
                    checkouts: vec![RepositoryCheckout {
                        path: SHOP.into(),
                        branch: "main".into(),
                        main_repo: None,
                        origin: String::new(),
                        other_remotes: None,
                    }],
                    ..RepositoryPlace::default()
                })
                .collect(),
        }],
        ..RepositoriesReadResultMessage::new()
    })
}

fn launcher_serving(state: InitialStateMessage) -> Daemon {
    let daemon = scripted().state(state);
    daemon
        .on("repositories_read", |_: &Request| {
            shop_cloned_on(&[("home", "Victors-Air", "here")])
        })
        .on("delegation_preferences_get", |_: &Request| {
            message(DelegationPreferencesResultMessage {
                success: true,
                preferences: Some(DelegationPreferences::default()),
                ..DelegationPreferencesResultMessage::new()
            })
        })
        .on("get_recent_locations", |_: &Request| {
            message(RecentLocationsResultMessage {
                success: true,
                home_path: Some("/home/me".into()),
                recent_locations: [(SHOP, true), ("/home/me/projects/api", false)]
                    .iter()
                    .map(|(path, repo)| RecentLocation {
                        path: (*path).into(),
                        last_seen: "2026-11-13T08:00:00Z".into(),
                        use_count: 1,
                        repo_root: repo.then(|| (*path).into()),
                        ..RecentLocation::default()
                    })
                    .collect(),
                ..RecentLocationsResultMessage::new()
            })
        })
        .on("browse_directory", |_: &Request| {
            message(BrowseDirectoryResultMessage {
                success: true,
                directory: "/home/me/projects".into(),
                home_path: Some("/home/me".into()),
                entries: ["shop", "site"]
                    .iter()
                    .map(|name| DirectoryEntry {
                        name: (*name).into(),
                        path: format!("/home/me/projects/{name}"),
                        is_dir: true,
                        is_repo: Some(*name == "shop"),
                    })
                    .collect(),
                ..BrowseDirectoryResultMessage::new()
            })
        })
        .on("get_repo_info", |_: &Request| {
            message(GetRepoInfoResultMessage {
                success: true,
                info: Some(RepoInfo {
                    repo: SHOP.into(),
                    current_branch: "main".into(),
                    default_branch: "main".into(),
                    worktrees: vec![Worktree {
                        path: format!("{SHOP}--feature"),
                        branch: "feature".into(),
                        main_repo: SHOP.into(),
                        ..Worktree::default()
                    }],
                    ..RepoInfo::default()
                }),
                ..GetRepoInfoResultMessage::new()
            })
        });
    daemon
}

fn launcher_dialog(dark: bool) {
    let mut world = start(launcher_daemon(dark, false));
    press(&mut world, Action::SessionNew);
    snap(&mut world, "launcher-dialog", dark);
    world.gesture(|app| app.press("alt+t"));
    snap(&mut world, "launcher-dialog-terminal", dark);
    world.gesture(|app| app.press("alt+n"));
    world.gesture(|app| app.type_text("Launch post"));
    snap(&mut world, "launcher-dialog-note", dark);
}

fn launcher_lists(dark: bool) {
    let mut harnesses = attn_testkit::built_in_harnesses();
    for harness in &mut harnesses {
        if let Some(chat) = harness.chat.as_mut() {
            chat.offered = true;
            chat.options.yolo = true;
        }
    }
    for (id, name) in [("agy", "Agy"), ("opencode", "OpenCode"), ("pi", "Pi")] {
        harnesses.push(Harness {
            id: id.into(),
            name: name.into(),
            chat: Some(attn_protocol::HarnessAdapter {
                installation: attn_protocol::HarnessInstallation::Installed,
                offered: true,
                options: attn_protocol::HarnessOptions {
                    yolo: id != "pi",
                    ..attn_protocol::HarnessOptions::default()
                },
                ..attn_protocol::HarnessAdapter::default()
            }),
            ..Harness::default()
        });
    }
    for lists in ["clis_first", "chats_first", "clis", "chats"] {
        let mut state = launcher_state(dark, false);
        if let Some(settings) = state.settings.as_mut() {
            settings.insert("chat_agents_enabled".into(), "true".into());
            settings.insert("launcher_lists".into(), lists.into());
        }
        let daemon = launcher_serving(state);
        daemon.set_harnesses(harnesses.clone());
        let mut world = start(daemon);
        press(&mut world, Action::SessionNew);
        snap(&mut world, &format!("launcher-lists-{lists}"), dark);
        if lists == "chats_first" {
            world.gesture(|app| app.press("alt+5"));
            snap(&mut world, "launcher-lists-chat-always-yolo", dark);
        }
    }
}

fn launcher_dialog_last(dark: bool) {
    let daemon = launcher_daemon(dark, false);
    daemon.on("get_recent_locations", |_: &Request| {
        message(RecentLocationsResultMessage {
            success: true,
            home_path: Some("/home/me".into()),
            recent_locations: ["shop", "api", "site", "docs", "infra", "mobile"]
                .iter()
                .map(|name| RecentLocation {
                    path: format!("/home/me/projects/{name}"),
                    last_seen: "2026-11-13T08:00:00Z".into(),
                    use_count: 1,
                    ..RecentLocation::default()
                })
                .collect(),
            ..RecentLocationsResultMessage::new()
        })
    });
    let mut world = start(daemon);
    press(&mut world, Action::SessionNew);
    world.gesture(|app| {
        app.key(KeyEvent {
            key: Key::Up,
            mods: Mods::default(),
        })
    });
    snap(&mut world, "launcher-dialog-last", dark);
}

fn launcher_where(dark: bool) {
    let mut world = start(launcher_daemon(dark, false));
    press(&mut world, Action::SessionNew);
    world.gesture(|app| app.type_text(SHOP));
    world.gesture(|app| {
        app.key(KeyEvent {
            key: Key::Tab,
            mods: Mods::default(),
        })
    });
    world.gesture(|app| app.type_text("feat"));
    snap(&mut world, "launcher-where", dark);
}

fn launcher_browse(dark: bool) {
    let mut world = start(launcher_daemon(dark, false));
    press(&mut world, Action::SessionNew);
    world.gesture(|app| app.type_text("~/projects/s"));
    world.advance(std::time::Duration::from_millis(200));
    snap(&mut world, "launcher-browse", dark);
}

fn launcher_yolo_caption(dark: bool) {
    let mut world = start(launcher_daemon(dark, false));
    press(&mut world, Action::SessionNew);
    world.gesture(|app| {
        let [x, y, w, h] = app
            .runtime
            .elements()
            .into_iter()
            .find(|e| e.text.as_deref() == Some("YOLO"))
            .expect("the YOLO caption is drawn")
            .visible;
        app.click_at((x + w / 2.0, y + h / 2.0));
        app.move_to((10.0, 10.0));
    });
    snap(&mut world, "launcher-yolo-caption", dark);
}

fn launcher_missing_harness(dark: bool) {
    const SANDBOX: &str = "outpost-ai";
    let mut state = launcher_state(dark, false);
    state.outposts = Some(vec![OutpostInfo {
        id: SANDBOX.into(),
        name: "ai-sandbox".into(),
        destination: "ai-sandbox:2200".into(),
        state: attn_protocol::OutpostState::Connected,
        reach: attn_protocol::OutpostReach::Reachable,
        state_since: "2026-11-13T08:00:00Z".into(),
        ..OutpostInfo::default()
    }]);
    let daemon = launcher_serving(state);
    daemon
        .on("repositories_read", |_: &Request| {
            shop_cloned_on(&[(SANDBOX, "ai-sandbox", "reachable")])
        })
        .on("get_recent_locations", |_: &Request| {
            message(RecentLocationsResultMessage {
                success: true,
                home_path: Some("/home/me".into()),
                recent_locations: vec![RecentLocation {
                    host: Some(SANDBOX.into()),
                    path: SHOP.into(),
                    repo_root: Some(SHOP.into()),
                    last_seen: "2026-11-13T08:00:00Z".into(),
                    use_count: 1,
                }],
                ..RecentLocationsResultMessage::new()
            })
        })
        .on("agent_catalog", |r: &Request| {
            let machine = r["host"].as_str().unwrap_or_default().to_owned();
            message(AgentCatalogResultMessage {
                success: true,
                host: machine.clone(),
                catalog: Some(AgentCatalogResult {
                    machine,
                    harnesses: ["claude", "codex"]
                        .iter()
                        .map(|id| Harness {
                            id: (*id).into(),
                            name: (*id).into(),
                            terminal: Some(attn_protocol::HarnessAdapter {
                                installation: if *id == "codex" {
                                    attn_protocol::HarnessInstallation::Installed
                                } else {
                                    attn_protocol::HarnessInstallation::Missing
                                },
                                ..attn_protocol::HarnessAdapter::default()
                            }),
                            ..Harness::default()
                        })
                        .collect(),
                    ..AgentCatalogResult::default()
                }),
                ..AgentCatalogResultMessage::new()
            })
        });
    let mut world = start(daemon);
    press(&mut world, Action::SessionNew);
    world.gesture(|app| app.type_text("ai-sandbox:shop"));
    snap(&mut world, "launcher-missing-harness", dark);
}

fn shown(name: &str) -> String {
    if mode().long {
        format!("{name}-{LONG_NAME}")
    } else {
        name.to_owned()
    }
}

fn launcher_outposts(dark: bool, inline: bool, typed: Option<&str>) {
    launcher_outposts_from(dark, inline, typed, false);
}

fn remote_home_launcher(dark: bool) {
    launcher_outposts_from(dark, false, None, true);
}

fn launcher_outposts_from(dark: bool, inline: bool, typed: Option<&str>, relaying: bool) {
    let outpost = |id: &str, name: &str, state: &str, reach: &str| OutpostInfo {
        id: id.into(),
        name: name.into(),
        destination: format!("{name}:2200"),
        state: attn_protocol::OutpostState::from_wire(state),
        reach: attn_protocol::OutpostReach::from_wire(reach),
        state_since: "2026-11-13T08:00:00Z".into(),
        ..OutpostInfo::default()
    };
    let mut state = launcher_state(dark, inline);
    state.outposts = Some(vec![
        outpost("outpost-ai", "ai-sandbox", "connected", "reachable"),
        outpost("outpost-field", "field-lab", "lost", "unreachable"),
    ]);
    let daemon = launcher_serving(state);
    let daemon = if relaying {
        daemon.relaying_to("mac", "oma")
    } else {
        daemon
    };
    daemon
        .on("repositories_read", |_: &Request| {
            shop_cloned_on(&[
                ("home", "Victors-Air", "here"),
                ("outpost-ai", "ai-sandbox", "reachable"),
            ])
        })
        .on("get_recent_locations", |_: &Request| {
            let recent = |host: Option<&str>, path: &str, repo: bool| RecentLocation {
                host: host.map(str::to_owned),
                path: path.into(),
                repo_root: repo.then(|| path.into()),
                last_seen: "2026-11-13T08:00:00Z".into(),
                use_count: 1,
            };
            message(RecentLocationsResultMessage {
                success: true,
                home_path: Some("/home/me".into()),
                recent_locations: vec![
                    recent(Some("outpost-ai"), SHOP, true),
                    recent(None, SHOP, true),
                    recent(Some("outpost-field"), "/home/me/sensor-data", false),
                    recent(None, "/home/me/notes", false),
                ],
                ..RecentLocationsResultMessage::new()
            })
        })
        .on("agent_catalog", |r: &Request| {
            let machine = r["host"].as_str().unwrap_or_default().to_owned();
            message(AgentCatalogResultMessage {
                success: true,
                host: machine.clone(),
                catalog: Some(AgentCatalogResult {
                    machine,
                    harnesses: ["claude", "codex"]
                        .iter()
                        .map(|id| Harness {
                            id: (*id).into(),
                            name: (*id).into(),
                            terminal: Some(attn_protocol::HarnessAdapter {
                                installation: attn_protocol::HarnessInstallation::Installed,
                                ..attn_protocol::HarnessAdapter::default()
                            }),
                            ..Harness::default()
                        })
                        .collect(),
                    ..AgentCatalogResult::default()
                }),
                ..AgentCatalogResultMessage::new()
            })
        });
    let mut world = start(daemon);
    if !inline {
        press(&mut world, Action::SessionNew);
    }
    let name = match typed {
        Some(folder) => {
            world.gesture(|app| app.type_text(&format!("{}:{folder}", shown("ai-sandbox"))));
            world.advance(std::time::Duration::from_millis(200));
            "launcher-outposts-browse"
        }
        None if relaying => "remote-home-launcher",
        None if inline => "launcher-outposts-inline",
        None => "launcher-outposts",
    };
    snap(&mut world, name, dark);
}

#[derive(Clone, Copy)]
enum Routed {
    Rows,
    Typed,
    Places,
    Cold,
    Tips,
    Unread,
    UnreadPath,
}

const AIR: &str = "/Users/victor";
const OMA: &str = "/home/victor";

/// The launcher on the prototype's data (s-6vb56f): this
/// Mac is Victors-Air; attn has a clone on it and two on oma, is pinned to oma and lacks ai-sandbox;
/// shell-config holds victorarias/dotfiles; field-lab did not answer.
fn launcher_routed(dark: bool, step: Routed) {
    let outpost = |id: &str, state: &str, reach: &str, home: Option<&str>| OutpostInfo {
        id: id.into(),
        name: id.into(),
        destination: format!("{id}:2200"),
        state: attn_protocol::OutpostState::from_wire(state),
        reach: attn_protocol::OutpostReach::from_wire(reach),
        state_since: "2026-11-13T08:00:00Z".into(),
        home: home.map(str::to_owned),
        ..OutpostInfo::default()
    };
    let mut state = launcher_state(dark, false);
    state.outposts = Some(vec![
        outpost("oma", "connected", "reachable", Some(OMA)),
        outpost("ai-sandbox", "connected", "reachable", Some(OMA)),
        outpost("field-lab", "lost", "unreachable", None),
    ]);
    let daemon = launcher_serving(state);
    daemon
        .on("get_recent_locations", |_: &Request| {
            let recent =
                |host: Option<&str>, path: String, repo: bool, minutes: i64| RecentLocation {
                    host: host.map(str::to_owned),
                    repo_root: repo.then(|| path.clone()),
                    path,
                    last_seen: minutes_ago(minutes),
                    use_count: 1,
                };
            message(RecentLocationsResultMessage {
                success: true,
                home_path: Some(AIR.into()),
                recent_locations: vec![
                    recent(None, format!("{AIR}/projects/victor"), false, 12),
                    recent(None, format!("{AIR}/notes"), false, 15),
                    recent(Some("oma"), format!("{OMA}/projects/victor/attn"), true, 18),
                    recent(
                        Some("oma"),
                        format!("{OMA}/projects/victor/attn-automations"),
                        true,
                        20,
                    ),
                    recent(
                        None,
                        format!("{AIR}/projects/victor/shell-config"),
                        true,
                        120,
                    ),
                    recent(
                        None,
                        format!("{AIR}/attn-notebook-attn-3518f01e/crew/vesta"),
                        false,
                        360,
                    ),
                    recent(
                        Some("oma"),
                        format!("{OMA}/projects/victor/victor-cloud"),
                        true,
                        420,
                    ),
                    recent(
                        None,
                        format!("{AIR}/projects/victor/attn"),
                        true,
                        3 * 24 * 60,
                    ),
                ],
                ..RecentLocationsResultMessage::new()
            })
        })
        .on("repositories_read", |r: &Request| {
            let clone = |home: &str, folder: &str, branch: &str| RepositoryCheckout {
                path: format!("{home}/projects/victor/{folder}"),
                branch: branch.into(),
                main_repo: None,
                origin: String::new(),
                other_remotes: None,
            };
            let place = |machine: &str, name: &str, reach: &str, checkouts| RepositoryPlace {
                machine: machine.into(),
                name: name.into(),
                reach: attn_protocol::MachineReach::from_wire(reach),
                checkouts,
                ..RepositoryPlace::default()
            };
            let places = |air: Vec<RepositoryCheckout>, oma: Vec<RepositoryCheckout>| {
                vec![
                    place("home", "Victors-Air", "here", air),
                    place("oma", "oma", "reachable", oma),
                    place("ai-sandbox", "ai-sandbox", "reachable", vec![]),
                    RepositoryPlace {
                        unanswered: Some("not connected".into()),
                        ..place("field-lab", "field-lab", "unreachable", vec![])
                    },
                ]
            };
            let mut attn = places(
                vec![clone(AIR, "attn", "main")],
                vec![
                    clone(OMA, "attn", "main"),
                    clone(OMA, "attn-automations", "automations"),
                ],
            );
            attn[1].default_clone = Some(format!("{OMA}/projects/victor/attn-automations"));
            let repository =
                |identity: &str, name: &str, minutes: i64, pinned: bool, places| Repository {
                    identity: identity.into(),
                    name: name.into(),
                    last_used: Some(minutes_ago(minutes)),
                    pinned_to: pinned.then(|| "oma".to_owned()),
                    places,
                };
            message(RepositoriesReadResultMessage {
                request_id: r["request_id"].as_str().unwrap_or_default().into(),
                success: true,
                repositories: vec![
                    repository("github.com/solenesinc/attn", "attn", 18, true, attn),
                    repository(
                        "github.com/victorarias/dotfiles",
                        "dotfiles",
                        120,
                        false,
                        places(vec![clone(AIR, "shell-config", "main")], vec![]),
                    ),
                    repository(
                        "github.com/solenesinc/victor-cloud",
                        "victor-cloud",
                        420,
                        true,
                        places(vec![], vec![clone(OMA, "victor-cloud", "main")]),
                    ),
                ],
                ..RepositoriesReadResultMessage::new()
            })
        })
        .on("browse_directory", |r: &Request| {
            let home = if r["host"].as_str().is_some_and(|h| !h.is_empty()) {
                OMA
            } else {
                AIR
            };
            message(BrowseDirectoryResultMessage {
                success: true,
                directory: home.into(),
                home_path: Some(home.into()),
                ..BrowseDirectoryResultMessage::new()
            })
        });
    if matches!(step, Routed::Unread | Routed::UnreadPath) {
        daemon.on("repositories_read", |_: &Request| {
            message(RepositoriesReadResultMessage {
                success: false,
                error: Some("database is locked".into()),
                ..RepositoriesReadResultMessage::new()
            })
        });
    }
    let mut world = start(daemon);
    press(&mut world, Action::SessionNew);
    let name = match step {
        Routed::Rows => "launcher-routed",
        Routed::Typed => {
            world.gesture(|app| app.type_text("attn"));
            "launcher-routed-typed"
        }
        Routed::Places => {
            world.gesture(|app| app.type_text("attn"));
            world.gesture(|app| {
                app.key(KeyEvent {
                    key: Key::Right,
                    mods: Mods::default(),
                })
            });
            "launcher-routed-places"
        }
        Routed::Cold => {
            world.gesture(|app| app.type_text("acme/billing"));
            "launcher-routed-clone"
        }
        Routed::Tips => {
            world.gesture(|app| app.type_text("?"));
            "launcher-routed-tips"
        }
        Routed::Unread => "launcher-routed-unread",
        Routed::UnreadPath => {
            world.gesture(|app| app.type_text("~/projects"));
            "launcher-routed-unread-path"
        }
    };
    snap(&mut world, name, dark);
}

/// The routed launcher's tips on a home with no outposts.
fn launcher_routed_tips_alone(dark: bool) {
    let mut world = start(launcher_daemon(dark, false));
    press(&mut world, Action::SessionNew);
    world.gesture(|app| app.type_text("?"));
    snap(&mut world, "launcher-routed-tips-alone", dark);
}

fn shortcuts(dark: bool) {
    let mut world = with_document(dark);
    press(&mut world, Action::UiShowShortcuts);
    snap(&mut world, "shortcuts", dark);
}

fn agent_palette(dark: bool) {
    let mut world = with_document(dark);
    press(&mut world, Action::UiActionMenu);
    snap(&mut world, "agent-palette", dark);
}

fn profile_switcher(dark: bool) {
    let mut world = with_document(dark);
    press(&mut world, Action::ProfileSwitch);
    snap(&mut world, "profile-switcher", dark);
}

fn whats_new(dark: bool, steps: usize, name: &str) {
    let mut world = with_document(dark);
    run(&mut world, Action::OpenWhatsNew);
    for _ in 0..steps {
        tap(&mut world, Key::Right);
    }
    world.advance(std::time::Duration::from_secs(2));
    snap(&mut world, name, dark);
}

fn tap(world: &mut World, key: Key) {
    world.gesture(|app| {
        app.key(KeyEvent {
            key,
            mods: Mods::default(),
        })
    });
}

/// Costs over the last 7 days as a copy of a real home's model call log summed them on
/// 2026-11-30, when that home had no notice runs yet.
fn settings_costs(dark: bool) {
    let task =
        |task: &str, purpose: Option<&str>, calls, tokens_in, tokens_out, cost_usd, unpriced| {
            attn_protocol::TaskCost {
                task: task.into(),
                purpose: purpose.map(str::to_owned),
                calls,
                tokens_in,
                tokens_out,
                cost_usd,
                has_unpriced_usage: unpriced,
            }
        };
    let costs = attn_protocol::ModelCosts {
        days: 7,
        tasks: vec![
            task(
                "classifier",
                None,
                139,
                4_399_802,
                28_795,
                0.176_635_9,
                true,
            ),
            task(
                "paired-sender",
                Some("dictation-refine"),
                18,
                58_172,
                6_517,
                0.128_314_6,
                true,
            ),
            task(
                "attention-supervisor",
                None,
                14,
                369_542,
                4_883,
                0.018_334_39,
                false,
            ),
        ],
        notice_runs: Some(attn_protocol::NoticeRunCost::default()),
    };
    let mut world = settings_world(
        dark,
        "costs",
        "costs",
        &[],
        |_| {},
        |daemon| {
            daemon.on("model_costs", move |r: &Request| {
                message(attn_protocol::ModelCostsResultEvent {
                    request_id: r["request_id"].as_str().map(str::to_owned),
                    success: true,
                    model_costs: Some(costs.clone()),
                    ..attn_protocol::ModelCostsResultEvent::new()
                })
            });
        },
    );
    snap(&mut world, "settings-costs", dark);
}

fn settings_skills(dark: bool) {
    let mut world = settings_world(
        dark,
        "skills",
        "skills",
        &[("attn_stack_enabled", "true")],
        |_| {},
        |daemon| {
            daemon.on("delegation_preferences_get", |_: &Request| {
                message(attn_protocol::DelegationPreferencesResultMessage {
                    success: true,
                    preferences: Some(attn_protocol::DelegationPreferences {
                        workflow_skill_enabled: true,
                        ..attn_protocol::DelegationPreferences::default()
                    }),
                    templates: Some(Vec::new()),
                    expanded_roles: Some(Vec::new()),
                    workflow_skill_paths: Some(Vec::new()),
                    ..attn_protocol::DelegationPreferencesResultMessage::new()
                })
            });
        },
    );
    snap(&mut world, "settings-skills", dark);
}

fn settings_analytics(dark: bool) {
    let mut state = initial(dark, document_tile("m", "/repo/plan.md"), seeds());
    if let Some(settings) = state.settings.as_mut() {
        settings.insert("analytics.enabled".into(), "true".into());
    }
    let mut world = start(scripted().state(state));
    press(&mut world, Action::UiOpenSettings);
    click(&mut world, Target::key("settings.search.field"));
    world.gesture(|app| app.type_text("analytics"));
    click(&mut world, Target::key("settings.nav.analytics"));
    snap(&mut world, "settings-analytics", dark);

    let off = settings_world(
        dark,
        "analytics",
        "analytics",
        &[("analytics.enabled", "false")],
        |_| {},
        |_| {},
    );
    let mut off = off;
    snap(&mut off, "settings-analytics-off", dark);
}

/// Analytics with a new vent of the longest real text and a done one, sharing on and its
/// status read: the list with its chosen vent, then the machine settings open. `smallest` shows
/// it at 800x600 at the largest text, top and bottom.
/// A vent written in Japanese, long enough to run the selected row's column past a screen; its
/// scene also has sharing refused, the review's worst case for Send.
const LONG_CJK_VENT: &str = "`attn seed tend` が拒否されました。シードは二時間前に終了したセッションが保持しており、`attn seed park` には担当者のセッション ID が必要ですが、拒否メッセージにはその ID がどこにも書かれていません。社内プラットフォームの作業ツリー /Users/someone/プロジェクト/社内プラットフォーム/InternationalEngineeringObservability で docs/internal/garden.md と CLI のソースを読み、古い担当はセッションが閉じられたときにだけ外れることをやっと見つけました。次の担当者が同じ調査を繰り返さないように、拒否メッセージに担当者のセッションと、それを閉じる方法を書いてほしいです。";

#[derive(Clone, Copy, PartialEq)]
enum Chosen {
    Usual,
    Japanese,
    Folded,
}

fn settings_analytics_populated(dark: bool, smallest: bool) {
    analytics_populated(dark, smallest, Chosen::Usual);
}

fn settings_analytics_show_all(dark: bool) {
    analytics_populated(dark, false, Chosen::Folded);
}

fn settings_analytics_cjk(dark: bool) {
    analytics_populated(dark, false, Chosen::Japanese);
}

fn analytics_populated(dark: bool, smallest: bool, chosen: Chosen) {
    let cjk = chosen == Chosen::Japanese;
    let folded = "The daemon refused to write the settings after the user opened Analytics while its outpost was unreachable. ".repeat(6);
    let build = attn_protocol::AnalyticsBuild {
        version: "0.42.1".into(),
        commit: "a3f9e1c22".into(),
        channel: "source".into(),
        dirty: true,
        os: "darwin".into(),
        arch: "arm64".into(),
        ..attn_protocol::AnalyticsBuild::default()
    };
    let vent = |id: &str, label: &str, text: &str, done: bool| attn_protocol::Vent {
        id: id.into(),
        session_id: attn_protocol::SessionID::new("s1"),
        kind: attn_protocol::VentKind::Attn,
        text: text.into(),
        created_at: "2026-11-19T14:02:11Z".into(),
        dismissed_at: done.then(|| "2026-11-19T15:00:00Z".into()),
        context: attn_protocol::VentContext {
            session_label: label.into(),
            harness: "claude".into(),
            harness_version: Some("2.4.1".into()),
            model: Some("claude-opus-5-5".into()),
            model_requested: Some("opus".into()),
            build: build.clone(),
            experimental: vec!["asks_enabled".into(), "chat_agents_enabled".into()],
            ..attn_protocol::VentContext::default()
        },
        ..attn_protocol::Vent::default()
    };
    let mut settings = vec![
        ("analytics.enabled", "true"),
        ("analytics.sharing_enabled", "true"),
    ];
    if smallest {
        settings.push(("uiScale", "1.5"));
    }
    let mut world = settings_world(
        dark,
        "analytics",
        "analytics",
        &settings,
        |state| {
            state.vents = Some(vec![
                vent(
                    "v-new",
                    "engineering observability staging review of the garden bell staleness",
                    if cjk {
                        LONG_CJK_VENT
                    } else if chosen == Chosen::Folded {
                        &folded
                    } else {
                        "`attn seed tend s-f68sja` refused: the seed is held by a session that ended two hours ago, and attn seed park needs the tender's session id, which the refusal never names. I had to read docs/internal/garden.md and the CLI source at /Users/someone/projects/victor/attn--a-worktree-with-a-long-name/cli/src/seed/tend.rs to find that a stale claim clears only when its session is closed."
                    },
                    false,
                ),
                vent(
                    "v-done",
                    "songcheck deploy",
                    "kubectl cannot reach the cluster.",
                    true,
                ),
            ]);
        },
        move |daemon| {
            daemon.on("get_analytics_status", move |r: &Request| {
                message(attn_protocol::GetAnalyticsStatusResultMessage {
                    request_id: r["request_id"].as_str().unwrap_or_default().into(),
                    success: true,
                    records: 40,
                    bytes: 4096,
                    waiting: 12,
                    last_sent_at: Some("2026-11-19T14:00:12Z".into()),
                    ingest_url: "https://attn-telemetry.caketroll.cloud".into(),
                    last_refusal: cjk.then(|| {
                        "Analytics upload returned 413: this outpost exceeded the server's request size limit. 接続設定を確認してから同期を再試行してください。".into()
                    }),
                    ..attn_protocol::GetAnalyticsStatusResultMessage::new()
                })
            });
        },
    );
    let name = if smallest {
        "settings-smallest-analytics"
    } else if cjk {
        "settings-analytics-cjk"
    } else if chosen == Chosen::Folded {
        "settings-analytics-show-all"
    } else {
        "settings-analytics-populated"
    };
    if smallest {
        world.resize((800.0, 600.0));
    }
    if chosen == Chosen::Folded {
        world.gesture(|app| app.click(Target::key("settings.analytics.vent.more")));
    }
    snap(&mut world, name, dark);
    if chosen != Chosen::Usual {
        return;
    }
    tap(&mut world, Key::Text("m".into()));
    world.gesture(|app| {
        app.update(|_, tx| tx.scroll_into_view_in("settings.body", "settings.analytics.machine"))
    });
    snap(&mut world, &format!("{name}-machine"), dark);
    if smallest {
        world.gesture(|app| app.update(|_, tx| tx.scroll_to_bottom_instant("settings.body")));
        snap(&mut world, &format!("{name}-bottom"), dark);
    }
}

fn settings_section(
    dark: bool,
    section: &str,
    search: &str,
    settings: &[(&str, &str)],
    answer: impl FnOnce(&Daemon),
) {
    let mut world = settings_world(dark, section, search, settings, |_| {}, answer);
    snap(&mut world, &format!("settings-{section}"), dark);
}

fn settings_machines_move(dark: bool) {
    let build = "0.13.0 (source git:home, protocol current)";
    let mut world = settings_world(
        dark,
        "machines",
        "machines",
        &[],
        |state| {
            state.home_build = Some(build.into());
            state.outposts = Some(vec![OutpostInfo {
                id: "studio".into(),
                name: "studio".into(),
                destination: "me@studio".into(),
                state: attn_protocol::OutpostState::Connected,
                reach: attn_protocol::OutpostReach::Reachable,
                state_since: "2026-10-18T18:00:00Z".into(),
                build: Some(build.into()),
                ..OutpostInfo::default()
            }]);
        },
        |daemon| {
            daemon.on("home_move_status", |_: &Request| {
                json!({"event": "home_move_result", "success": true, "home_move": {"step": "none", "checks": [], "paths": []}})
            });
            daemon.on("home_move", |r: &Request| {
                (r["check"] == true).then(|| {
                    json!({"event": "home_move_result", "success": true, "home_move": {
                        "step": "checked", "to": "studio", "sleeps": true,
                        "checks": [
                            {"name": "connected", "ok": true}, {"name": "build", "ok": true},
                            {"name": "gh", "ok": true}, {"name": "disk", "ok": true},
                        ],
                        "paths": [
                            {"record": "crew", "id": "chief", "name": "Chief", "field": "home_dir", "path": "/Users/me/attn-notebook/crew/chief",
                             "state": "follows", "to": "/home/me/attn-notebook/crew/chief", "effect": "Chief can't start or file its letter.", "fix": "attn crew set Chief --home <folder>"},
                            {"record": "automation", "id": "3", "name": "Deps update", "field": "location.path", "path": "/Users/me/code/api",
                             "state": "missing", "remote": "github.com/me/api", "effect": "Deps update's runs fail.", "fix": "attn automation set 3 --path location.path=<folder>"},
                        ],
                        "agents": [
                            {"session_id": "chief-1", "name": "Chief", "kind": "crew", "state": "in_session", "chief": true},
                            {"session_id": "run-1", "name": "Nightly triage", "kind": "automation", "state": "running", "since": "2026-10-18T17:46:00Z"},
                        ],
                    }})
                })
            });
        },
    );
    click(&mut world, Target::key("settings.machine.studio"));
    click(&mut world, Target::key("settings.machine.studio.move"));
    snap(&mut world, "settings-machines-move", dark);
    click(&mut world, Target::key("settings.machine.studio.move.go"));
    let request_id = world.daemon.sent_of("home_move")[1]["request_id"].clone();
    world.daemon.emit(json!({"event": "home_move_progress", "request_id": request_id, "id": "m-1", "step": "wrap-up", "waiting": [
        {"session_id": "chief-1", "name": "Chief", "kind": "crew", "state": "writing_letter", "chief": true},
        {"session_id": "run-1", "name": "Nightly triage", "kind": "automation", "state": "running", "since": "2026-10-18T17:46:00Z"},
    ]}));
    world.settle();
    snap(&mut world, "settings-machines-wrap-up", dark);
    world
        .daemon
        .emit(json!({"event": "home_move_progress", "request_id": request_id, "id": "m-1", "step": "copy"}));
    world.daemon.emit(json!({"event": "home_move_progress", "request_id": request_id, "id": "m-1", "step": "copy", "bytes": 432_013_312, "total": 1_503_238_554}));
    world.settle();
    snap(&mut world, "settings-machines-moving", dark);
    world.gesture(|app| {
        app.key(rune::KeyEvent {
            key: rune::Key::Escape,
            mods: rune::Mods::default(),
        })
    });
    world.settle();
    snap(&mut world, "home-move-band", dark);
}

fn settings_machines_remove_dial_in(dark: bool) {
    let mut world = settings_world(
        dark,
        "machines",
        "machines",
        &[],
        |state| {
            state.outposts = Some(vec![OutpostInfo {
                id: "laptop".into(),
                name: "laptop".into(),
                state: attn_protocol::OutpostState::Refused,
                reach: attn_protocol::OutpostReach::Unreachable,
                state_since: "2026-10-18T18:00:00Z".into(),
                dials_home: Some(true),
                ..OutpostInfo::default()
            }]);
            state.sessions.get_or_insert_with(Vec::new).push(Session {
                id: attn_protocol::SessionID::new("laptop-shell"),
                label: "laptop shell".into(),
                agent: "shell".into(),
                state: attn_protocol::SessionState::Idle,
                profile_id: ProfileID::new("work"),
                host: Some("laptop".into()),
                ..Session::default()
            });
        },
        |_| {},
    );
    click(&mut world, Target::key("settings.machine.laptop"));
    click(&mut world, Target::key("settings.machine.laptop.remove"));
    snap(&mut world, "settings-machines-remove-dial-in", dark);
}

fn settings_world(
    dark: bool,
    section: &str,
    search: &str,
    settings: &[(&str, &str)],
    change: impl FnOnce(&mut InitialStateMessage),
    answer: impl FnOnce(&Daemon),
) -> World {
    let mut state = initial(dark, document_tile("m", "/repo/plan.md"), seeds());
    if let Some(set) = state.settings.as_mut() {
        set.extend(settings.iter().map(|&(k, v)| (k.to_owned(), v.to_owned())));
    }
    change(&mut state);
    let daemon = scripted().state(state);
    answer(&daemon);
    let mut world = start(daemon);
    press(&mut world, Action::UiOpenSettings);
    click(&mut world, Target::key("settings.search.field"));
    world.gesture(|app| app.type_text(search));
    click(&mut world, Target::key(format!("settings.nav.{section}")));
    world
}

fn settings_bottom(dark: bool, section: &str, search: &str) {
    let defaults: &[(&str, &str)] = match section {
        "desktop" => &[
            ("projects_directory", "~/projects"),
            ("notebook.root.effective", "/Users/me/attn-notebook"),
            ("worktree_cleanup_idle_days", "7"),
        ],
        "general" => &[("narrowest_tile_cols", "66")],
        _ => &[],
    };
    let mut world = settings_world(dark, section, search, defaults, |_| {}, |_| {});
    world.gesture(|app| app.update(|_, tx| tx.scroll_to_bottom_instant("settings.body")));
    snap(&mut world, &format!("settings-{section}-bottom"), dark);
}

struct NoPages;

impl browser::BrowserHost for NoPages {
    fn open(&mut self, _: &PageId, _: &str, _: &[browser::Tab], _: usize) {}
    fn open_tab(&mut self, _: &PageId, _: browser::Tab) {}
    fn insert_tab(&mut self, _: &PageId, _: usize, _: browser::Tab) {}
    fn tabs(&self, _: &PageId) -> Option<browser::OpenTabs> {
        None
    }
    fn pin_tab(&mut self, _: &PageId, _: usize, _: bool) {}
    fn name_tab(&mut self, _: &PageId, _: usize, _: &str) {}
    fn select_tab(&mut self, _: &PageId, _: usize) {}
    fn close_tab(&mut self, _: &PageId, _: usize) {}
    fn navigate(&mut self, _: &PageId, _: &str) {}
    fn reload(&mut self, _: &PageId) {}
    fn navigate_behind(&mut self, _: &PageId, _: usize, _: &str) {}
    fn reload_behind(&mut self, _: &PageId) {}
    fn back(&mut self, _: &PageId) {}
    fn forward(&mut self, _: &PageId) {}
    fn address_at(&self, _: &PageId, _: browser::Step) -> Option<String> {
        None
    }
    fn zoom(&mut self, _: &PageId, _: attn_app::Zoom) {}
    fn find(&mut self, _: &PageId, _: &str, _: &str, _: browser::Seek) {}
    fn stop_finding(&mut self, _: &PageId, _: &str) {}
    fn close(&mut self, _: &PageId) {}
    fn place(&mut self, _: &PageId, _: Option<browser::Placement>) -> bool {
        false
    }
    fn bring_home(&mut self, _: &PageId) {}
    fn focus(&mut self, _: &PageId, _: bool) {}
    fn control(&mut self, _: &PageId, _: browser::Control) {}
}

const EXTENSIONS: [&str; 8] = [
    "Dark Reader",
    "1Password",
    "uBlock Origin Lite",
    "React Developer Tools",
    "Vimium",
    "JSON Viewer",
    "Grammar Check",
    "Color Picker",
];

fn put_browser_profile(folder: &std::path::Path, full: bool) {
    let profile = folder.join(PROFILE);
    std::fs::create_dir_all(&profile).expect("make the profile's folder");
    let visited: Vec<Value> = (0..214)
        .map(|n| json!({"url": format!("https://docs.example/{n}"), "title": "Docs", "visits": 1, "last": 0.0}))
        .collect();
    std::fs::write(
        profile.join("attn-history.json"),
        json!(visited).to_string(),
    )
    .expect("write the history");
    if !full {
        return;
    }
    for (n, name) in EXTENSIONS.iter().enumerate() {
        let id: String = std::iter::repeat_n(char::from(b'a' + n as u8), 32).collect();
        let unpacked = profile.join("attn-extensions").join(id);
        std::fs::create_dir_all(&unpacked).expect("make the extension's folder");
        std::fs::write(
            unpacked.join("manifest.json"),
            json!({"name": name, "version": format!("4.{n}.0"), "manifest_version": 3}).to_string(),
        )
        .expect("write the manifest");
    }
    let sites: serde_json::Map<String, Value> = (0..8)
        .map(|n| {
            let allowed = n % 3 != 2;
            (
                format!("https://calls-{n}.example"),
                json!({"camera": allowed, "microphone": true}),
            )
        })
        .collect();
    std::fs::write(
        profile.join("attn-permissions.json"),
        json!(sites).to_string(),
    )
    .expect("write the choices");
}

#[derive(Clone, Copy)]
struct BrowserPage {
    name: &'static str,
    on: bool,
    turned: Option<bool>,
    failed: bool,
    engine: bool,
    full: bool,
    visited: bool,
}

fn settings_browser(dark: bool) {
    let running = BrowserPage {
        name: "running",
        on: true,
        turned: None,
        failed: false,
        engine: true,
        full: false,
        visited: true,
    };
    for page in [
        BrowserPage {
            name: "off",
            on: false,
            visited: false,
            ..running
        },
        BrowserPage {
            name: "off-history",
            on: false,
            ..running
        },
        BrowserPage {
            name: "off-until-restart",
            turned: Some(false),
            ..running
        },
        BrowserPage {
            name: "waiting",
            on: false,
            turned: Some(true),
            visited: false,
            ..running
        },
        BrowserPage {
            name: "failed",
            failed: true,
            visited: false,
            ..running
        },
        BrowserPage {
            name: "no-engine",
            engine: false,
            visited: false,
            ..running
        },
        BrowserPage {
            name: "empty",
            visited: false,
            ..running
        },
        BrowserPage {
            name: "running",
            full: true,
            ..running
        },
    ] {
        settings_browser_page(dark, &page);
    }
}

fn settings_browser_page(dark: bool, page: &BrowserPage) {
    let name = format!("settings-browser-{}", page.name);
    if !drawing(&name) {
        return;
    }
    let folder = tempfile::tempdir().expect("a temporary folder");
    let (framework, chrome) = (
        folder.path().join("framework"),
        folder.path().join("chrome"),
    );
    if page.engine {
        std::fs::create_dir(&framework).expect("make the engine's folder");
    }
    std::fs::create_dir_all(chrome.join("Default")).expect("make Chrome's profile");
    std::fs::write(chrome.join("Default/Cookies"), b"").expect("make Chrome's store");
    let guard = folder.path().join("starting");
    if page.failed {
        std::fs::write(&guard, b"").expect("leave the guard");
    }
    let profiles = folder.path().join("profiles");
    if page.visited {
        put_browser_profile(&profiles, page.full);
    }
    let away = std::sync::Arc::new(|_: browser::chrome::Work| {});
    browser::use_hosts(
        Box::new(NoPages),
        Some(browser::Chromium {
            framework,
            profiles,
            guard,
            chrome: Some(browser::chrome::Chrome {
                folder: chrome,
                key: std::sync::Arc::new(|| Err("the tour has no password".into())),
                away,
            }),
            ready: Box::new(|| Ok(())),
            start: Box::new(|| Err("the tour starts no engine".into())),
        }),
    );
    let setting = "browser_chromium_enabled";
    let on = [(setting, "true")];
    let settings = if page.on { &on[..] } else { &[] };
    let mut world = settings_world(dark, "browser", "browser", settings, |_| {}, |_| {});
    if let Some(on) = page.turned {
        let theme = if dark { "dark" } else { "light" };
        world.daemon.emit(SettingsUpdatedMessage {
            settings: Some(
                [
                    (setting.to_owned(), on.to_string()),
                    ("theme".to_owned(), theme.to_owned()),
                ]
                .into(),
            ),
            ..SettingsUpdatedMessage::new()
        });
        world.settle();
    }
    let show = |world: &mut World, key: &str| {
        world.gesture(|app| {
            let key = key.to_owned();
            app.update(move |_, tx| tx.scroll_center_in_instant("settings.body", key))
        });
    };
    show(&mut world, "settings.flag.browser_chromium_enabled");
    snap(&mut world, &name, dark);
    if !page.full {
        return;
    }
    show(&mut world, "settings.chromium.permissions");
    snap(&mut world, &format!("{name}-middle"), dark);
    world.gesture(|app| app.update(|_, tx| tx.scroll_to_bottom_instant("settings.body")));
    snap(&mut world, &format!("{name}-bottom"), dark);
    click(&mut world, Target::key("settings.chromium.import.open"));
    browser::hear(browser::Heard::ChromeSites {
        profile: PROFILE.into(),
        from: "Default".into(),
        result: Ok((0..30)
            .map(|n| browser::chrome::Site {
                domain: format!("shop-{n}.example"),
                cookies: n + 1,
                tracker: n > 25,
            })
            .collect()),
    });
    world.gesture(|app| app.update(|_, _| {}));
    world.settle();
    show(&mut world, "settings.chromium.import.filter");
    snap(&mut world, &format!("{name}-import"), dark);
}

fn settings_sounds(dark: bool) {
    for (name, settings, lacks_player) in [
        ("off", &[][..], false),
        ("on", &[("desktop_audio_enabled", "true")][..], false),
        ("no-player", &[("desktop_audio_enabled", "true")][..], true),
    ] {
        let mut world = settings_world(dark, "general", "", settings, |_| {}, |_| {});
        world.lack_sound_player(lacks_player);
        click(&mut world, Target::key("settings.nav.hygiene"));
        world.gesture(|app| {
            app.update(|_, tx| {
                tx.scroll_center_in_instant("settings.body", "settings.block.sounds")
            })
        });
        snap(&mut world, &format!("settings-sounds-{name}"), dark);
    }
}

fn settings_smallest(dark: bool) {
    let settings = [
        ("uiScale", "1.5"),
        ("gardenScale", "1.4"),
        ("narrowest_tile_cols", "66"),
        (
            "projects_directory",
            "/home/someone/projects/社内プラットフォーム/InternationalEngineeringObservability",
        ),
    ];
    for (section, search) in [("desktop", "files"), ("general", "appearance")] {
        let mut world = settings_world(dark, section, search, &settings, |_| {}, |_| {});
        world.resize((800.0, 600.0));
        snap(&mut world, &format!("settings-smallest-{section}"), dark);
        if section == "general" {
            world.gesture(|app| {
                app.update(|_, tx| {
                    tx.scroll_center_in_instant("settings.body", "settings.block.font-size")
                })
            });
            snap(&mut world, "settings-smallest-general-font-size", dark);
            world.gesture(|app| app.update(|_, tx| tx.scroll_to_bottom_instant("settings.body")));
            snap(&mut world, "settings-smallest-general-bottom", dark);
        }
    }
}

fn settings_connectivity(dark: bool) {
    let mut world = settings_world(
        dark,
        "connectivity",
        "github",
        &[],
        |state| {
            state.github_polling_off_reason =
                Some("GitHub polling is off: gh is not installed".into());
        },
        |_| {},
    );
    snap(&mut world, "settings-connectivity", dark);
}

fn settings_models(dark: bool) {
    settings_section(dark, "models", "models", &[], |daemon| {
        daemon.set_harnesses(vec![attn_testkit::built_in_harnesses().remove(0)]);
        daemon.on("harness_models", |r: &Request| {
            message(HarnessModelsResultMessage {
                request_id: r["request_id"].as_str().unwrap_or_default().into(),
                success: true,
                models: vec![HarnessModel {
                    harness: "claude".into(),
                    id: "mock-agent-1".into(),
                    name: "Mock agent 1".into(),
                    access: attn_protocol::ModelCapabilitySupport::Unknown,
                    effort_support: attn_protocol::ModelCapabilitySupport::Unsupported,
                    tier_source: attn_protocol::ModelTierSource::None,
                    ..HarnessModel::default()
                }],
                ..HarnessModelsResultMessage::new()
            })
        });
    });
}

fn settings_models_chats(dark: bool) {
    let overrides = r#"[{"harness":"claude","kind":"chat","model":"haiku","tier":"standard"}]"#;
    let mut world = settings_world(
        dark,
        "models",
        "models",
        &[("model_tier_overrides", overrides)],
        |_| {},
        |daemon| {
            let mut claude = attn_testkit::built_in_harnesses().remove(0);
            claude.chat = claude.terminal.clone();
            daemon.set_harnesses(vec![claude]);
            daemon.on("harness_models", |r: &Request| {
                let chat = r["kind"] == "chat";
                let model = |id: &str, name: &str, tier: &str, source: &str| HarnessModel {
                    harness: "claude".into(),
                    id: id.into(),
                    name: name.into(),
                    access: attn_protocol::ModelCapabilitySupport::Unknown,
                    effort_support: attn_protocol::ModelCapabilitySupport::Unsupported,
                    tier: Some(attn_protocol::ModelTier::from_wire(tier)),
                    shipped_tier: Some(attn_protocol::ModelTier::from_wire(if id == "haiku" {
                        "light"
                    } else {
                        tier
                    })),
                    tier_source: attn_protocol::ModelTierSource::from_wire(source),
                    ..HarnessModel::default()
                };
                let (models, light) = if chat {
                    (
                        vec![
                            model("opus", "Opus", "deep", "shipped"),
                            model("haiku", "Haiku", "standard", "override"),
                        ],
                        None,
                    )
                } else {
                    (
                        vec![
                            model("opus", "Opus 5.5", "deep", "shipped"),
                            model("sonnet", "Sonnet 5.5", "standard", "shipped"),
                            model("haiku", "Haiku 5.5", "light", "shipped"),
                        ],
                        Some("haiku".into()),
                    )
                };
                message(HarnessModelsResultMessage {
                    request_id: r["request_id"].as_str().unwrap_or_default().into(),
                    success: true,
                    models,
                    tier_defaults: attn_protocol::TierDefaults {
                        light,
                        deep: Some("opus".into()),
                        ..attn_protocol::TierDefaults::default()
                    },
                    ..HarnessModelsResultMessage::new()
                })
            });
        },
    );
    snap(&mut world, "settings-models-chats", dark);
}

fn snapshot_answer(daemon: &Daemon) {
    daemon.on("support_snapshot", |_: &Request| {
        json!({
            "event": "support_snapshot_result",
            "protocol_version": "1",
            "daemon_instance_id": "daemon-home",
            "daemon_started_at_unix_ms": 1,
            "captured_at_unix_ms": 2,
            "backend": "worker",
            "warning_codes": [],
            "trace_capacity": 512,
            "trace_total": 0,
            "input_traces": [],
            "runtimes": [],
        })
    });
}

fn diagnostic_report(dark: bool) {
    let mut world = with_document_and(dark, snapshot_answer);
    run(&mut world, Action::CreateDiagnosticReport);
    snap(&mut world, "diagnostic-report", dark);
}

fn failing_plugin(daemon: &Daemon) {
    daemon.on("list_plugins", |_| {
            message(attn_protocol::PluginsUpdatedMessage {
                plugins: vec![attn_protocol::PluginInfo {
                    name: "services-pilot-worktrees-with-a-long-provider-name".into(),
                    version: "0.1.0".into(),
                    dir: "/Users/someone/src/attn-plugins/services-pilot-worktrees-with-a-long-provider-name".into(),
                    priority: 10,
                    runtime_state: "failed".into(),
                    health_status: Some("unhealthy".into()),
                    last_exit: Some("exit status 1: could not reach the provider's API at https://pilot.example.com/v2/worktrees after 3 attempts".into()),
                    can_uninstall: true,
                    ..attn_protocol::PluginInfo::default()
                }],
                issues: Some(vec![attn_protocol::PluginIssue {
                    path: "/Users/someone/src/attn-plugins/broken-plugin/attn-plugin.json".into(),
                    error: "manifest names a harness that no binary on PATH provides".into(),
                }]),
                ..attn_protocol::PluginsUpdatedMessage::new()
            })
        });
}

fn settings_plugin_priority_refused(dark: bool) {
    let mut world = settings_world(
        dark,
        "plugins",
        "plugins",
        &[("uiScale", "1.5")],
        |_| {},
        |daemon| {
            failing_plugin(daemon);
            daemon.on("set_plugin_priority", |r| {
                message(attn_protocol::PluginActionResultMessage {
                    action: "set_priority".into(),
                    name: r["name"].as_str().map(str::to_owned),
                    success: false,
                    error: Some("plugin priority must be between -1000000 and 1000000".into()),
                    ..attn_protocol::PluginActionResultMessage::new()
                })
            });
        },
    );
    world.resize((800.0, 600.0));
    let field = "settings.plugin.services-pilot-worktrees-with-a-long-provider-name.priority";
    world.gesture(|app| app.update(|_, tx| tx.scroll_into_view(field)));
    world.gesture(|app| app.click(Target::key(field)));
    for key in [Key::End, Key::Backspace, Key::Backspace] {
        world.gesture(|app| {
            app.key(KeyEvent {
                key,
                mods: Mods::default(),
            })
        });
    }
    world.gesture(|app| app.type_text("1000001"));
    world.gesture(|app| {
        app.key(KeyEvent {
            key: Key::Enter,
            mods: Mods::default(),
        })
    });
    snap(
        &mut world,
        "settings-smallest-plugins-priority-refused",
        dark,
    );
}

fn diagnostic_report_save_failed(dark: bool) {
    let mut world = popover_world(
        dark,
        |state| {
            if let Some(settings) = state.settings.as_mut() {
                settings.insert("uiScale".into(), SMALLEST_TEXT.into());
            }
        },
        snapshot_answer,
    );
    world.resize((800.0, 600.0));
    world.use_folders(attn_app::Folders::default());
    run(&mut world, Action::CreateDiagnosticReport);
    world.gesture(|app| app.click(Target::key("diagnostic-report.save")));
    world.answer_file_dialog(None);
    snap(&mut world, "diagnostic-report-save-failed", dark);
}

fn quick_capture_world(dark: bool) -> World {
    const CAPTURE_PROFILE: &str = "profile-0b7f2a3c-1111-4222-8333-444455556666";
    let crew = crew()
        .into_iter()
        .map(|member| CrewMember {
            profile_id: ProfileID::new(CAPTURE_PROFILE),
            ..member
        })
        .collect();
    let state = InitialStateMessage {
        selected_profile_id: Some(ProfileID::new(CAPTURE_PROFILE)),
        profiles: Some(vec![Profile {
            id: ProfileID::new(CAPTURE_PROFILE),
            name: "Work".into(),
            ..Profile::default()
        }]),
        crew: Some(crew),
        settings: settings(dark),
        ..InitialStateMessage::new()
    };
    let mut world = World::start_sized(scripted().state(state), window());
    run(&mut world, Action::OpenQuickCapture);
    world
}

fn quick_capture_empty(dark: bool) {
    let mut world = quick_capture_world(dark);
    snap_capture(&mut world, "quick-capture-empty", dark);
}

fn quick_capture(dark: bool) {
    let mut world = quick_capture_world(dark);
    world.capture_gesture(|panel| panel.type_text("Ship the cache fix"));
    snap_capture(&mut world, "quick-capture", dark);
}

fn quick_capture_mailboxes(dark: bool) {
    let mut world = quick_capture_world(dark);
    world.capture_gesture(|panel| panel.type_text("Ship the cache fix"));
    world.capture_gesture(|panel| panel.click(Target::key("capture.to")));
    snap_capture(&mut world, "quick-capture-mailboxes", dark);
}

fn notebook_open(dark: bool) -> World {
    let mut state = initial(dark, document_tile("m", "/repo/plan.md"), vec![]);
    if let Some(settings) = state.settings.as_mut() {
        settings.insert(
            "notebook.root.effective".to_owned(),
            "/home/me/notebook".to_owned(),
        );
    }
    let daemon = scripted().state(state);
    daemon
        .on("fs_list", |_: &Request| {
            let entry = |path: &str, is_dir: bool| {
                json!({ "path": path, "name": path, "is_dir": is_dir, "size": 1 })
            };
            json!({ "event": "fs_list_result", "success": true,
                "entries": [entry("journal", true), entry("todo.md", false)] })
        })
        .on("fs_index", |_: &Request| {
            json!({ "event": "fs_index_result", "success": true, "root": "/home/me/notebook",
                "files": ["journal/2026-11-14.md", "todo.md"], "truncated": false })
        })
        .on("fs_read", |req: &Request| file_read(req, NOTE));
    let mut world = start(daemon);
    world
        .automate("run", json!({ "name": "notebook.openFullscreen" }))
        .unwrap();
    world.settle();
    unfold_tree(&mut world, "notebook");
    click(&mut world, Target::key("notebook.file.todo.md"));
    world
}

fn notebook_file(dark: bool) {
    let mut world = notebook_open(dark);
    snap(&mut world, "notebook-file", dark);
}

/// The note the notebook screens open: a heading, a list with inline code, a link to a note
/// that is missing, and an HTML comment.
const NOTE: &str = "---\ntype: note\n---\n# Notebook\n\nThis folder is the journal attn writes on your behalf, and the knowledge it keeps.\n\n- `journal/` holds one `log.md` per day.\n- `knowledge/` holds a note per area, each with a `type`.\n\nLink to [an area note](knowledge/area.md) — not wikilinks.\n\n<!-- okf_version: 0.1 -->\n";

fn file_read(req: &Request, text: &str) -> Value {
    json!({ "event": "fs_read_result", "success": true,
        "result": { "path": req["path"], "content": text, "hash": "h1" } })
}

fn notebook_daemon(dark: bool, tile: Option<Value>) -> Daemon {
    let tile = tile.unwrap_or_else(notebook_tile);
    let alone = tile["tile_kind"] == "notebook";
    let mut state = initial(dark, tile.clone(), vec![]);
    if let Some(desktops) = state.desktops.as_mut().filter(|_| alone) {
        desktops[0].tree_json = tile.to_string();
        desktops[0].panes.clear();
        desktops[0].active_pane_id = "n".into();
    }
    if let Some(settings) = state.settings.as_mut() {
        settings.insert(
            "notebook.root.effective".to_owned(),
            "/home/me/notebook".to_owned(),
        );
    }
    let daemon = scripted().state(state);
    daemon
        .on("fs_list", |req: &Request| {
            let entry = |path: &str, is_dir: bool| {
                let name = path.rsplit('/').next().unwrap_or(path);
                json!({ "path": path, "name": name, "is_dir": is_dir, "size": 1 })
            };
            let entries = match req["path"].as_str().unwrap_or("") {
                "" => vec![
                    entry("crew", true),
                    entry("journal", true),
                    entry("knowledge", true),
                    entry("index.md", false),
                ],
                _ => vec![],
            };
            json!({ "event": "fs_list_result", "success": true, "entries": entries })
        })
        .on("fs_read", |req: &Request| file_read(req, NOTE))
        .on("fs_exists_many", |req: &Request| {
            let results: Vec<Value> = req["paths"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|path| json!({ "path": path, "exists": false }))
                .collect();
            json!({ "event": "fs_exists_many_result", "success": true, "results": results })
        })
        .on("notebook_backlinks", |_: &Request| {
            json!({ "event": "notebook_backlinks_result", "success": true, "entries": [] })
        })
        .on("fs_index", |_: &Request| {
            json!({ "event": "fs_index_result", "success": true, "root": "/home/me/notebook",
                "files": ["index.md", "journal/2026-11-14.md", "knowledge/attn.md"],
                "truncated": false })
        });
    daemon
}

fn notebook_tile() -> Value {
    json!({ "type": "tile", "tile_id": "n", "tile_kind": "notebook", "tile_params": "" })
}

fn notebook_tile_empty(dark: bool) {
    let mut world = start(notebook_daemon(dark, None));
    snap(&mut world, "notebook-tile-empty", dark);
}

fn notebook_tile_open(dark: bool) -> World {
    let mut world = start(notebook_daemon(dark, Some(notebook_tile_on("index.md"))));
    world.settle();
    world
}

fn notebook_tile_on(path: &str) -> Value {
    json!({ "type": "tile", "tile_id": "n", "tile_kind": "notebook", "tile_params": path })
}

fn pick_in_finder(world: &mut World, query: &str) {
    click(world, Target::key("notebook.finder.field"));
    world.gesture(|app| app.type_text(query));
    world.settle();
    world.gesture(|app| app.press("enter"));
    world.settle();
}

fn notebook_tile_note(dark: bool) {
    let mut world = notebook_tile_open(dark);
    snap(&mut world, "notebook-tile-note", dark);
}

const BLOCKS: &str = r##"{"v":1,"blocks":[
  {"id":"b_01","t":"h1","c":["Relay reconnect"]},
  {"id":"b_02","t":"p","c":["What we know about the drop, and what to try next."]},
  {"id":"b_03","t":"h2","c":["Findings"]},
  {"id":"b_04","t":"p","c":["The relay closes an idle socket after a minute, so a laptop that sleeps comes back to a dead one. The client only notices when it next writes."]},
  {"id":"b_05","t":"quote","kids":[{"id":"b_06","t":"p","c":["Keep it simple."]},{"id":"b_09","t":"p","c":["Measure first, then change one thing."]}]},
  {"id":"b_07","t":"todo","attrs":{"checked":false},"c":["Measure the time to the first byte after a wake"]},
  {"id":"b_08","t":"p","c":["Then decide on the keepalive."]}
]}"##;

fn block_document(dark: bool) {
    let daemon = notebook_daemon(dark, Some(notebook_tile_on("relay.attndoc")));
    daemon
        .on("fs_read", |req: &Request| {
            json!({ "event": "fs_read_result", "success": true,
                "result": { "path": req["path"], "content": BLOCKS, "hash": "h1" } })
        })
        .on("doc_block_open", |req: &Request| {
            json!({ "event": "doc_block_snapshot", "request_id": req["request_id"],
                "success": true, "doc": "bd", "path": "relay.attndoc", "client": "c", "rev": 1,
                "stamp": "s1", "doc_json": BLOCKS, "sidecar_json": "{}" })
        });
    let mut world = start(daemon);
    world.settle();
    snap(&mut world, "block-document", dark);
    let part = |part: &str| Target::key(format!("notebook.tile.n.editor.{part}"));
    let point_at = |world: &mut World, key: &str| {
        let [x, y, w, h] = world.screen().bounds(part(key)).expect("a block");
        world.gesture(|app| app.move_to((x + w / 2.0, y + h / 2.0)));
        world.advance(std::time::Duration::from_secs(1));
    };
    point_at(&mut world, "block.b_03.input");
    snap(&mut world, "block-document-hover", dark);
    point_at(&mut world, "block.b_06.input");
    snap(&mut world, "block-document-quote-hover", dark);
    click(&mut world, part("block.b_04.input"));
    world.gesture(|app| app.press("mod+a"));
    world.advance(std::time::Duration::from_secs(1));
    snap(&mut world, "block-document-format-bar", dark);
    click(&mut world, part("block.b_03.handle"));
    world.advance(std::time::Duration::from_secs(1));
    snap(&mut world, "block-document-block-menu", dark);
    world.gesture(|app| app.press("escape"));
    world.advance(std::time::Duration::from_secs(1));
    point_at(&mut world, "block.b_03.input");
    click(&mut world, part("block.b_03.add"));
    world.advance(std::time::Duration::from_secs(1));
    snap(&mut world, "block-document-add", dark);
    world.gesture(|app| app.type_text("/li"));
    world.advance(std::time::Duration::from_secs(1));
    snap(&mut world, "block-document-filter", dark);
}

fn notebook_tile_finder(dark: bool) {
    let mut world = notebook_tile_open(dark);
    run(&mut world, Action::FileOpen);
    snap(&mut world, "notebook-tile-finder", dark);
}

fn notebook_tile_find(dark: bool) {
    let mut world = notebook_tile_open(dark);
    click(&mut world, Target::key("notebook.tile.n.editor"));
    world.gesture(|app| app.press("mod+f"));
    world.settle();
    world.gesture(|app| app.type_text("note"));
    world.settle();
    snap(&mut world, "notebook-tile-find", dark);
}

fn notebook_note(dark: bool) {
    let mut world = start(notebook_daemon(
        dark,
        Some(document_tile("m", "/repo/plan.md")),
    ));
    world
        .automate("run", json!({ "name": "notebook.openFullscreen" }))
        .unwrap();
    world.settle();
    unfold_tree(&mut world, "notebook");
    click(&mut world, Target::key("notebook.file.index.md"));
    snap(&mut world, "notebook-note", dark);
}

/// A real note, as the Notebook's look was designed on: a title, sections, a task list, a quote,
/// code and a table.
const MANUSCRIPT: &str = "# Queue mode

When you finish prompting an agent, attn moves you to the next one that is waiting for you. It only works if attn knows, at every moment, which agents wait and which are busy, and that is harder than it looks.

## How a session is classified

The daemon reads each harness's hooks and its transcript. A session that ended its turn with a question is waiting; a session running a tool is busy. When a harness misses a turn, the classifier falls back to reading the terminal screen, and says so in `attn state explain`. See [Attention supervisor](attention-supervisor.md) for the agents that stop quietly.

- [x] Claude Code reports every turn through hooks
- [x] Codex reports through hooks and its transcript
- [ ] OpenCode: decide whether screen reading is enough

> The queue never moves you while you are typing.

## Breaking ties

Many people run five or more agents at once. In the event that two agents finish at the same moment, the queue utilizes the turn timestamps in order to break the tie, which keeps the order stable across app restarts.

```go
func next(waiting []Session) Session {
    sort.SliceStable(waiting, func(i, j int) bool {
        return waiting[i].SettledAt.Before(waiting[j].SettledAt)
    })
    return waiting[0]
}
```

| Harness | Turn signal | Fallback |
| --- | --- | --- |
| Claude Code | Hooks | Transcript |
| Codex | Hooks, transcript | Screen |
| OpenCode | Chat events | Screen |

## Flow

An agent works, ends its turn and waits for you; you prompt it, and the queue takes you to the next waiting agent until none are left.
";

fn manuscript_daemon(dark: bool, tile: Option<Value>) -> Daemon {
    let daemon = notebook_daemon(dark, tile);
    daemon
        .on("fs_list", |req: &Request| {
            let entry = |path: &str, is_dir: bool| {
                let name = path.rsplit('/').next().unwrap_or(path);
                json!({ "path": path, "name": name, "is_dir": is_dir, "size": 1 })
            };
            let entries = match req["path"].as_str().unwrap_or("") {
                "" => vec![
                    entry("design", true),
                    entry("journal", true),
                    entry("people", true),
                ],
                "design" => vec![
                    entry("design/attention-supervisor.md", false),
                    entry("design/desktops.md", false),
                    entry("design/queue-mode.md", false),
                ],
                _ => vec![],
            };
            json!({ "event": "fs_list_result", "success": true, "entries": entries })
        })
        .on("fs_read", |req: &Request| file_read(req, MANUSCRIPT))
        .on("fs_index", |_: &Request| {
            json!({ "event": "fs_index_result", "success": true, "root": "/home/me/notebook",
                "files": ["design/attention-supervisor.md", "design/desktops.md",
                    "design/queue-mode.md"],
                "truncated": false })
        });
    daemon
}

fn manuscript_open(dark: bool) -> World {
    let mut world = start(manuscript_daemon(
        dark,
        Some(document_tile("m", "/repo/plan.md")),
    ));
    world
        .automate("run", json!({ "name": "notebook.openFullscreen" }))
        .unwrap();
    world.settle();
    run(&mut world, Action::FileOpen);
    pick_in_finder(&mut world, "queue");
    world
}

fn manuscript_line(surface: &str, line: usize) -> Target {
    Target::key(format!("{surface}.editor.line.{line}"))
}

fn manuscript_line_of(starts: &str) -> usize {
    MANUSCRIPT
        .lines()
        .position(|l| l.starts_with(starts))
        .expect("the note has the line")
}

fn notebook_manuscript(dark: bool) {
    let mut world = manuscript_open(dark);
    let line = |starts| manuscript_line("notebook", manuscript_line_of(starts));
    click(&mut world, line("## How a session"));
    snap(&mut world, "notebook-manuscript", dark);
    click(&mut world, line("```go"));
    snap(&mut world, "notebook-manuscript-code", dark);
    click(&mut world, line("> The queue"));
    snap(&mut world, "notebook-manuscript-quote", dark);
    run(&mut world, Action::NotebookToggleFiles);
    world.settle();
    snap(&mut world, "notebook-manuscript-tree", dark);
    for key in ["down", "down", "enter"] {
        world.gesture(|app| app.press(key));
        world.settle();
    }
    snap(&mut world, "notebook-manuscript-outline", dark);
}

fn notebook_manuscript_narrow(dark: bool) {
    let daemon = manuscript_daemon(dark, Some(notebook_tile_on("design/queue-mode.md")));
    let mut world = World::start_sized(daemon, (900.0, 760.0));
    world.open_desktop();
    world.settle();
    let heading = manuscript_line_of("## How a session");
    click(&mut world, manuscript_line("notebook.tile.n", heading));
    snap(&mut world, "notebook-manuscript-narrow", dark);
}

fn long_note() -> String {
    let sections: String = (1..=60)
        .map(|i| format!("## Step {i}\n\nWhat step {i} changes, and why it comes here.\n\n"))
        .collect();
    format!("---\ntype: note\n---\n# The plan\n\n{sections}")
}

#[derive(Clone, Copy)]
enum Failure {
    Conflict,
    WriteError,
    LongWriteError,
}

fn notebook_failed_save(dark: bool, tile: bool, failure: Failure) {
    let on = match tile {
        true => notebook_tile_on("index.md"),
        false => document_tile("m", "/repo/plan.md"),
    };
    let daemon = notebook_daemon(dark, Some(on));
    daemon
        .on("fs_read", |req: &Request| {
            json!({ "event": "fs_read_result", "success": true,
                "result": { "path": req["path"], "content": long_note(), "hash": "h1" } })
        })
        .on("fs_write", move |req: &Request| match failure {
            Failure::Conflict => json!({ "event": "fs_write_result", "success": true,
                "result": { "path": req["path"], "conflict": true, "current_hash": "h2" } }),
            Failure::WriteError => json!({ "event": "fs_write_result", "success": false,
                "error": "fs_write: no space left on device" }),
            Failure::LongWriteError => json!({ "event": "fs_write_result", "success": false,
                "error": "open /tmp/notebook-save-review.WzYy6o/notebook-2693475008/engineering-platform-and-infrastructure/production-rollout-and-deployment/customer-migration-and-backfill/architecture-review-and-acceptance/europe-stockholm-hardware-replacement/dependencies-and-migration-state/release-coordination-and-communications/team-ownership-and-followup/本番環境のクラスタにおけるバックアップと復旧手順/内部インフラのリリース運用変更の検証タスク一覧/東京リージョン向けの障害復旧と段階的な移行作業/operator-guides-and-incident-reports/shift-handoff-and-investigation-notes/.index.md.tmp.1716.1795179264032749842: permission denied" }),
        });
    let mut world = start(daemon);
    let notebook = if tile {
        world.settle();
        "notebook.tile.n"
    } else {
        world
            .automate("run", json!({ "name": "notebook.openFullscreen" }))
            .unwrap();
        world.settle();
        "notebook"
    };
    let folded = world
        .screen()
        .find(Target::key(format!("{notebook}.files")))
        .is_none();
    unfold_tree(&mut world, notebook);
    world.gesture(|app| app.click(Target::key(format!("{notebook}.file.index.md"))));
    if folded {
        world.gesture(|app| app.click(Target::key(format!("{notebook}.fold.tree"))));
    }
    let scroll = format!("{notebook}.scroll");
    let [x, y, w, h] = world.screen().bounds(Target::key(&scroll)).unwrap();
    world.gesture(|app| app.runtime.wheel(x + w / 2.0, y + h / 2.0, -4000.0));
    let line = world
        .screen()
        .descendants(Target::key(&scroll))
        .into_iter()
        .filter_map(|n| n.key)
        .filter(|k| k.starts_with(&format!("{notebook}.editor.line.")))
        .find(|k| {
            world
                .screen()
                .bounds(Target::key(k))
                .is_some_and(|[_, top, _, _]| top > y + h / 2.0 && top < y + h - 40.0)
        })
        .expect("a line of the note in view");
    world.gesture(|app| {
        app.click(Target::key(line));
        app.press("end");
        app.type_text(" Typed far down.");
    });
    world.advance(std::time::Duration::from_millis(700));
    let name = match (tile, failure) {
        (false, Failure::Conflict) => "notebook-conflict",
        (false, Failure::WriteError) => "notebook-save-error",
        (true, Failure::Conflict) => "notebook-tile-conflict",
        (true, Failure::WriteError) => "notebook-tile-save-error",
        (false, Failure::LongWriteError) => "notebook-long-save-error",
        (true, Failure::LongWriteError) => "notebook-tile-long-save-error",
    };
    snap(&mut world, name, dark);
}

fn notebook_finder(dark: bool) {
    let mut world = notebook_open(dark);
    run(&mut world, Action::FileOpen);
    snap(&mut world, "notebook-finder", dark);
}

fn settings_delegation(dark: bool) {
    let mut world = empty_delegation_world(dark, &[]);
    snap(&mut world, "settings-delegation", dark);
    let mut world = empty_delegation_world(dark, &[("uiScale", "1.5")]);
    world.resize((800.0, 600.0));
    world.gesture(|app| {
        app.update(|_, tx| {
            tx.scroll_center_in_instant("settings.body", "settings.delegation.adopt")
        })
    });
    snap(&mut world, "settings-delegation-empty-smallest", dark);
}

fn empty_delegation_world(dark: bool, settings: &[(&str, &str)]) -> World {
    settings_world(
        dark,
        "delegation",
        "delegation",
        settings,
        |_| {},
        |daemon| {
            daemon.on("delegation_preferences_get", |r: &Request| {
                message(DelegationPreferencesResultMessage {
                    request_id: r["request_id"].as_str().unwrap_or_default().into(),
                    success: true,
                    preferences: Some(DelegationPreferences::default()),
                    templates: Some(vec![DelegationRole {
                        id: "builder".into(),
                        builtin: Some(attn_protocol::BuiltinDelegationRole::Builder),
                        ..DelegationRole::default()
                    }]),
                    expanded_roles: Some(Vec::new()),
                    workflow_skill_paths: Some(Vec::new()),
                    ..DelegationPreferencesResultMessage::new()
                })
            });
        },
    )
}

fn route(harness: &str, model: &str, effort: &str) -> DelegationSelection {
    DelegationSelection {
        harness: harness.into(),
        kind: None,
        model: model.into(),
        effort: effort.into(),
    }
}

fn delegation_role(
    id: &str,
    name: &str,
    icon: &str,
    description: &str,
    choices: Vec<(&str, &str, &str, DelegationSelection)>,
) -> DelegationRole {
    DelegationRole {
        id: id.into(),
        name: name.into(),
        icon: icon.into(),
        enabled: true,
        description: description.into(),
        instructions:
            "Implement the agreed brief. Report what you verified and what you could not.".into(),
        default_choice_id: choices.first().map_or_else(String::new, |c| c.0.into()),
        choices: choices
            .into_iter()
            .map(|(id, name, when, selection)| DelegationChoice {
                id: id.into(),
                name: name.into(),
                when: when.into(),
                off: None,
                selection,
            })
            .collect(),
        builtin: None,
    }
}

fn delegation_roles() -> Vec<DelegationRole> {
    let builder = DelegationRole {
        builtin: Some(attn_protocol::BuiltinDelegationRole::Builder),
        ..delegation_role(
            "builder",
            "Builder",
            "code",
            "Implements an agreed brief or plan, and reports what it verified.",
            vec![
                ("default", "", "", route("claude", "opus", "high")),
                (
                    "fast",
                    "Fast",
                    "Small edits with one clear answer, such as a rename or a copy change.",
                    route("claude", "sonnet", "medium"),
                ),
                ("unnamed", "", "", route("codex", "", "")),
            ],
        )
    };
    let orchestrator = delegation_role(
        "orchestrator",
        "Orchestrator",
        "layers",
        "Runs an agreed plan through Builders and reviews their work.",
        vec![("default", "", "", DelegationSelection::default())],
    );
    let reviewer = DelegationRole {
        enabled: false,
        ..delegation_role(
            "reviewer",
            "Reviewer",
            "search",
            "Reviews a change against its plan before it lands.",
            vec![
                ("default", "", "", route("claude", "opus", "high")),
                (
                    "second",
                    "Second opinion",
                    "A change that is costly to reverse.",
                    route("codex", "", ""),
                ),
            ],
        )
    };
    vec![builder, orchestrator, reviewer]
}

fn delegation_scene(
    dark: bool,
    name: &str,
    enabled: bool,
    failure: Option<&'static str>,
    settings: &[(&str, &str)],
    then: impl FnOnce(&mut World),
) {
    let mut world = settings_world(
        dark,
        "delegation",
        "delegation",
        settings,
        |_| {},
        move |daemon| {
            delegation_preferences(daemon, enabled, failure);
            daemon.on("harness_models", |r: &Request| {
                let model = |id: &str, name: &str, tier: &str| HarnessModel {
                    harness: "claude".into(),
                    id: id.into(),
                    name: name.into(),
                    access: attn_protocol::ModelCapabilitySupport::Unknown,
                    effort_support: attn_protocol::ModelCapabilitySupport::Supported,
                    effort_levels: ["low", "medium", "high"].map(String::from).to_vec(),
                    tier: Some(attn_protocol::ModelTier::from_wire(tier)),
                    shipped_tier: Some(attn_protocol::ModelTier::from_wire(tier)),
                    tier_source: attn_protocol::ModelTierSource::Shipped,
                    ..HarnessModel::default()
                };
                message(HarnessModelsResultMessage {
                    request_id: r["request_id"].as_str().unwrap_or_default().into(),
                    success: true,
                    models: vec![
                        model("opus", "Opus 5.5", "deep"),
                        model("sonnet", "Sonnet 5.5", "standard"),
                    ],
                    ..HarnessModelsResultMessage::new()
                })
            });
        },
    );
    then(&mut world);
    snap(&mut world, name, dark);
}

fn delegation_preferences(daemon: &Daemon, enabled: bool, failure: Option<&'static str>) {
    daemon.set_harnesses(attn_testkit::built_in_harnesses());
    daemon.on("delegation_preferences_get", move |r: &Request| {
        let roles = delegation_roles();
        message(DelegationPreferencesResultMessage {
            request_id: r["request_id"].as_str().unwrap_or_default().into(),
            success: failure.is_none(),
            error: failure.map(String::from),
            preferences: failure.is_none().then(|| DelegationPreferences {
                enabled,
                revision: 3,
                workflow_skill_enabled: true,
                roles: roles.clone(),
                fallback: DelegationFallback {
                    instructions: String::new(),
                    selection: route("claude", "sonnet", "medium"),
                },
            }),
            templates: Some(vec![roles[0].clone()]),
            expanded_roles: Some(roles),
            workflow_skill_paths: Some(Vec::new()),
            ..DelegationPreferencesResultMessage::new()
        })
    });
}

fn delegation_answers(daemon: &Daemon) {
    delegation_preferences(daemon, true, None);
    picker_models(daemon);
}

fn open_builder(world: &mut World) {
    world.gesture(|app| app.click(Target::key("settings.delegation.role.builder")));
}

fn settings_delegation_table(dark: bool) {
    delegation_scene(dark, "settings-delegation-roles", true, None, &[], |_| {});
    delegation_scene(
        dark,
        "settings-delegation-open",
        true,
        None,
        &[],
        open_builder,
    );
    delegation_scene(
        dark,
        "settings-delegation-alternative",
        true,
        None,
        &[],
        |world| {
            open_builder(world);
            world.gesture(|app| {
                app.click(Target::key("settings.delegation.alternative.builder/fast"))
            });
        },
    );
    delegation_scene(
        dark,
        "settings-delegation-narrow",
        true,
        None,
        &[],
        |world| {
            world.resize((800.0, SIZE.1));
            open_builder(world);
        },
    );
    delegation_scene(
        dark,
        "settings-delegation-smallest-open",
        true,
        None,
        &[("uiScale", "1.5")],
        |world| {
            world.resize((800.0, 600.0));
            open_builder(world);
            world.gesture(|app| {
                app.update(|_, tx| {
                    tx.scroll_center_in_instant(
                        "settings.body",
                        "settings.delegation.role.builder",
                    );
                    tx.focus("settings.delegation.role.builder", true);
                })
            });
            snap(world, "settings-delegation-smallest-focused", dark);
            world.gesture(|app| {
                app.update(|_, tx| {
                    tx.scroll_center_in_instant(
                        "settings.body",
                        "settings.delegation.alternative.builder/fast",
                    )
                })
            });
        },
    );
    delegation_scene(dark, "settings-delegation-off", false, None, &[], |_| {});
    delegation_scene(
        dark,
        "settings-delegation-failed",
        true,
        Some("Couldn't read the delegation table: the daemon is restarting."),
        &[],
        |_| {},
    );
}

fn settings_phones(dark: bool) {
    let answer = |daemon: &Daemon| {
        daemon.on("phones_get", |_: &Request| {
            message(PhonesUpdatedMessage {
                link: PhoneLink {
                    state: attn_protocol::PhoneLinkState::Connected,
                    cloud_url: "https://cloud.attn.codes".into(),
                    ..PhoneLink::default()
                },
                ..PhonesUpdatedMessage::new()
            })
        });
    };
    settings_section(
        dark,
        "phones",
        "phones",
        &[("phone_access_enabled", "true")],
        answer,
    );
    let mut off = settings_world(
        dark,
        "phones",
        "phones",
        &[("phone_access_enabled", "false")],
        |_| {},
        answer,
    );
    snap(&mut off, "settings-phones-off", dark);
}

fn settings_phones_rules(dark: bool) {
    let mut world = settings_world(
        dark,
        "phones",
        "phones",
        &[
            ("phone_access_enabled", "true"),
            ("phone_push.roles", "crew,builder"),
            ("phone_push.asks_always", "on"),
        ],
        |_| {},
        |daemon| {
            daemon.on("phones_get", |_: &Request| {
                message(PhonesUpdatedMessage {
                    link: PhoneLink {
                        state: attn_protocol::PhoneLinkState::Connected,
                        cloud_url: "https://cloud.attn.codes".into(),
                        ..PhoneLink::default()
                    },
                    ..PhonesUpdatedMessage::new()
                })
            });
        },
    );
    snap(&mut world, "settings-phones-rules", dark);
}

fn settings_updates(dark: bool) {
    settings_section(
        dark,
        "updates",
        "updates",
        &[
            ("update_install_kind", "release_app"),
            ("update_current_version", "0.13.0"),
            ("update_current_commit", "abcdef1234567"),
            ("update_available_version", "0.14.0"),
        ],
        |_| {},
    );
}

fn settings_nightly(dark: bool) {
    let nightly = "0.20.1-nightly.20261231";
    for (name, facts) in [
        (
            "settings-updates-nightly-offered",
            vec![
                ("update_current_version", nightly),
                ("update_available_version", "0.20.1-nightly.20270101"),
            ],
        ),
        (
            "settings-updates-nightly-back-to-releases",
            vec![
                ("update_current_version", nightly),
                ("update_channel", "release"),
                ("update_checked_at", "2026-12-31T08:00:00Z"),
            ],
        ),
        (
            "settings-updates-release-to-nightly",
            vec![
                ("update_current_version", "0.20.0"),
                ("update_channel", "nightly"),
                ("update_available_version", nightly),
            ],
        ),
    ] {
        let mut settings = vec![
            ("update_install_kind", "release_app"),
            ("update_current_commit", "36d9996a2ea7"),
        ];
        settings.extend(facts);
        let mut world = settings_world(dark, "updates", "updates", &settings, |_| {}, |_| {});
        snap(&mut world, name, dark);
    }
}

fn settings_brout(dark: bool) {
    const TWO: &str = r#"{"routing":["typesafe/jev-latest","gateway/gpt-6-luna"],"providers":{"typesafe":{"api_key":true},"gateway":{"protocol":"openai","base_url":"https://gateway.example.com/openai","headers":{"x-api-key":true}}}}"#;
    let answer = |daemon: &Daemon| {
        daemon.on("brout_test", |r: &Request| {
            let model = r["model"].as_str().unwrap_or_default().to_owned();
            let failing = model.starts_with("gateway/");
            let error = failing.then(|| format!("{model} answered 401: invalid API key"));
            message(attn_protocol::BroutResultMessage {
                request_id: r["request_id"].as_str().unwrap_or_default().to_owned(),
                success: true,
                test: Some(attn_protocol::BroutTestResult {
                    model,
                    status: if failing { 401 } else { 200 },
                    error,
                    duration_ms: 180,
                }),
                ..attn_protocol::BroutResultMessage::new()
            })
        });
        daemon.on("brout_apply", |r: &Request| {
            message(attn_protocol::BroutResultMessage {
                request_id: r["request_id"].as_str().unwrap_or_default().to_owned(),
                success: false,
                error: Some(
                    "providers.gateway needs base_url; a custom systemone provider has no default"
                        .into(),
                ),
                field: Some("providers.gateway.base_url".into()),
                ..attn_protocol::BroutResultMessage::new()
            })
        });
    };
    let mut empty = settings_world(
        dark,
        "decision",
        "decision",
        &[
            ("brout.state", "off: no routing entry"),
            (
                "brout.endpoint_state",
                r#"{"kind":"no_routing","detail":"no routing entry"}"#,
            ),
        ],
        |_| {},
        |_| {},
    );
    snap(&mut empty, "settings-decision-empty", dark);

    let settings = [
        ("brout.config", TWO),
        ("brout.secrets", "set (keychain)"),
        ("brout.state", "serving 127.0.0.1:7979"),
        (
            "brout.endpoint_state",
            r#"{"kind":"serving","text":"serving 127.0.0.1:7979"}"#,
        ),
    ];
    let mut world = settings_world(dark, "decision", "decision", &settings, |_| {}, answer);
    click(&mut world, Target::key("settings.brout.test-all"));
    snap(&mut world, "settings-decision-two-providers", dark);

    click(
        &mut world,
        Target::key("settings.brout.provider.gateway.edit"),
    );
    world.gesture(|app| {
        app.update(|_, tx| {
            tx.scroll_center_in_instant("settings.body", "settings.brout.editor.api-key.field")
        })
    });
    snap(&mut world, "settings-decision-editor", dark);

    click(
        &mut world,
        Target::key("settings.brout.editor.protocol.systemone"),
    );
    click(
        &mut world,
        Target::key("settings.brout.editor.header.x-api-key"),
    );
    world.gesture(|app| app.type_text("hv-team-91b2"));
    click(&mut world, Target::key("settings.brout.editor.base-url"));
    for _ in 0.."https://gateway.example.com/openai".len() {
        tap(&mut world, Key::Backspace);
    }
    click(&mut world, Target::key("settings.brout.editor.save"));
    world.gesture(|app| {
        app.update(|_, tx| {
            tx.scroll_center_in_instant("settings.body", "settings.brout.editor.base-url.field")
        })
    });
    snap(&mut world, "settings-decision-refusal", dark);

    let off: Vec<_> = std::iter::once(("attention_supervisor", "false"))
        .chain(settings)
        .collect();
    let mut off = settings_world(dark, "decision", "decision", &off, |_| {}, |_| {});
    snap(&mut off, "settings-decision-off", dark);
}

/// The daemon's refusal of every setting write, as a long one echoing a path it could not make.
const LONG_REFUSAL: &str = "cannot create directory /Users/someone/プロジェクト/社内プラットフォーム/InternationalEngineeringObservability/ワークツリー: permission denied";

fn refusing(daemon: &Daemon) {
    daemon.on("set_setting", |r: &Request| {
        message(attn_protocol::SettingsUpdatedMessage {
            request_id: r["request_id"].as_str().map(str::to_owned),
            changed_key: r["key"].as_str().map(str::to_owned),
            success: Some(false),
            error: Some(LONG_REFUSAL.into()),
            ..attn_protocol::SettingsUpdatedMessage::new()
        })
    });
}

fn settings_refused(dark: bool, section: &str, search: &str, setting: &str, typed: &str) {
    for smallest in [false, true] {
        let scale: &[(&str, &str)] = if smallest { &[("uiScale", "1.5")] } else { &[] };
        let mut world = settings_world(dark, section, search, scale, |_| {}, refusing);
        if smallest {
            world.resize((800.0, 600.0));
        }
        let field = format!("settings.setting.{setting}");
        world.gesture(|app| {
            app.update(|_, tx| tx.scroll_center_in_instant("settings.body", &field))
        });
        click(&mut world, Target::key(field.clone()));
        world.gesture(|app| app.type_text(typed));
        tap(&mut world, Key::Enter);
        world.gesture(|app| {
            app.update(|_, tx| tx.scroll_center_in_instant("settings.body", &field))
        });
        let name = if smallest {
            "settings-smallest"
        } else {
            "settings"
        };
        snap(&mut world, &format!("{name}-{section}-refused"), dark);
    }
}

fn settings_pricing(dark: bool) {
    const LONG_MODEL: &str =
        "anthropic.claude-opus-5-5-20261101-v1:0-with-extended-thinking-eu-north-1";
    let rates = r#"{"input_usd_per_mtok":15,"output_usd_per_mtok":75,"cache_read_usd_per_mtok":1.5,"cache_write_5m_usd_per_mtok":18.75,"cache_write_1h_usd_per_mtok":30}"#;
    let long = format!("session_cost.price.{LONG_MODEL}");
    let settings = [
        (long.as_str(), rates),
        (
            "session_cost.price.gpt-6-astra",
            r#"{"input_usd_per_mtok":3}"#,
        ),
        ("session_cost.billed_as.codex-auto-review", "gpt-6-sol"),
    ];
    let mut world = settings_world(dark, "agents", "agents", &settings, |_| {}, refusing);
    let focus = |world: &mut World, key: String| {
        world.gesture(move |app| app.update(move |_, tx| tx.focus(key, true)));
    };
    focus(&mut world, "settings.pricing".to_owned());
    tap(&mut world, Key::Text(" ".into()));
    let rate = format!("settings.setting.{long}#cache_read_usd_per_mtok");
    focus(&mut world, rate.clone());
    world.gesture(|app| app.type_text("5"));
    tap(&mut world, Key::Enter);
    world.gesture(|app| app.update(|_, tx| tx.scroll_center_in_instant("settings.body", &rate)));
    snap(&mut world, "settings-agents-pricing-refused", dark);
    for (key, typed) in [
        ("settings.price-new.model", "gpt-6-astra"),
        ("settings.price-new.input_usd_per_mtok", "2"),
    ] {
        focus(&mut world, key.to_owned());
        world.gesture(|app| app.type_text(typed));
    }
    world.gesture(|app| app.update(|_, tx| tx.scroll_to_bottom_instant("settings.body")));
    snap(&mut world, "settings-agents-pricing-new", dark);
    let trigger = "settings.price.billed-as-trigger";
    focus(&mut world, trigger.to_owned());
    tap(&mut world, Key::Text(" ".into()));
    snap(&mut world, "settings-agents-pricing-billed-as", dark);
}

fn settings_refused_rows(dark: bool) {
    let mut world = settings_world(
        dark,
        "senders",
        "senders",
        &[],
        |_| {},
        |daemon| {
            daemon.on("senders_get", |_: &Request| {
                let sender = |id: &str, name: &str| attn_protocol::PairedSender {
                    id: id.into(),
                    name: name.into(),
                    kind: None,
                    created_at: "2026-11-01T09:00:00Z".into(),
                    last_used_at: Some("2026-11-19T17:45:00Z".into()),
                };
                message(attn_protocol::SendersUpdatedMessage {
                    senders: vec![
                        sender("s1", "engineering-observability-staging-deploy-bot"),
                        sender("s2", "ci"),
                    ],
                    ..attn_protocol::SendersUpdatedMessage::new()
                })
            });
            daemon.on("sender_unpair", |_: &Request| {
                message(attn_protocol::SenderUnpairResultMessage {
                    success: false,
                    error: Some(LONG_REFUSAL.into()),
                    ..attn_protocol::SenderUnpairResultMessage::new()
                })
            });
        },
    );
    world.gesture(|app| {
        app.update(|_, tx| {
            tx.scroll_center_in_instant("settings.body", "settings.sender.s1.remove")
        })
    });
    world.gesture(|app| app.click(Target::key("settings.sender.s1.remove")));
    snap(&mut world, "settings-senders-refused", dark);
    let mut world = settings_world(
        dark,
        "phones",
        "phones",
        &[("phone_access_enabled", "true")],
        |_| {},
        |daemon| {
            daemon.on("phones_get", |_: &Request| {
                let phone =
                    |device: &str, name: &str, connected: bool| attn_protocol::PhonePairing {
                        device_id: device.into(),
                        profile_id: ProfileID::new(PROFILE),
                        name: name.into(),
                        created_at: "2026-11-02T10:00:00Z".into(),
                        last_seen_at: "2026-11-18T21:10:00Z".into(),
                        connected,
                        ..attn_protocol::PhonePairing::default()
                    };
                message(PhonesUpdatedMessage {
                    link: PhoneLink {
                        state: attn_protocol::PhoneLinkState::Connected,
                        cloud_url: "https://cloud.attn.codes".into(),
                        ..PhoneLink::default()
                    },
                    pairings: vec![
                        phone(
                            "d1",
                            "Alexandra Konstantinopoulou’s iPhone 17 Pro Max",
                            false,
                        ),
                        phone("d2", "iPad", true),
                    ],
                    ..PhonesUpdatedMessage::new()
                })
            });
            daemon.on("phone_pairing_revoke", |_: &Request| {
                message(attn_protocol::PhonePairingRevokeResultMessage {
                    success: false,
                    error: Some(LONG_REFUSAL.into()),
                    ..attn_protocol::PhonePairingRevokeResultMessage::new()
                })
            });
        },
    );
    let revoke = format!("settings.phone.{PROFILE}.d1.revoke");
    world.gesture(|app| app.update(|_, tx| tx.scroll_center_in_instant("settings.body", &revoke)));
    world.gesture(|app| app.click(Target::key(revoke.clone())));
    snap(&mut world, "settings-phones-refused", dark);
}

fn settings_route_picker(dark: bool) {
    const LONG_MODEL: &str =
        "anthropic.claude-opus-5-5-20261101-v1:0-with-extended-thinking-eu-north-1";
    let shots: [(&str, Option<&str>, bool); 5] = [
        ("settings-route-picker", None, false),
        (
            "settings-route-picker-no-match",
            Some("zz-no-such-model"),
            false,
        ),
        ("settings-route-picker-exact", Some(LONG_MODEL), false),
        ("settings-smallest-route-picker", None, true),
        (
            "settings-smallest-route-picker-exact",
            Some(LONG_MODEL),
            true,
        ),
    ];
    for (name, typed, smallest) in shots {
        let scale: &[(&str, &str)] = if smallest { &[("uiScale", "1.5")] } else { &[] };
        let mut world = settings_world(
            dark,
            "agents",
            "agents",
            scale,
            |_| {},
            |daemon| {
                daemon.set_harnesses(attn_testkit::built_in_harnesses());
                daemon.on("harness_models", |r: &Request| {
                    let model = |id: &str, name: &str, tier: &str| HarnessModel {
                        harness: "claude".into(),
                        id: id.into(),
                        name: name.into(),
                        access: attn_protocol::ModelCapabilitySupport::Unknown,
                        effort_support: attn_protocol::ModelCapabilitySupport::Supported,
                        effort_levels: ["low", "medium", "high"].map(String::from).to_vec(),
                        tier: Some(attn_protocol::ModelTier::from_wire(tier)),
                        shipped_tier: Some(attn_protocol::ModelTier::from_wire(tier)),
                        tier_source: attn_protocol::ModelTierSource::Shipped,
                        ..HarnessModel::default()
                    };
                    message(HarnessModelsResultMessage {
                        request_id: r["request_id"].as_str().unwrap_or_default().into(),
                        success: true,
                        models: vec![
                            model("opus", "Opus 5.5", "deep"),
                            model("sonnet", "Sonnet 5.5", "standard"),
                            model(LONG_MODEL, LONG_MODEL, "deep"),
                        ],
                        ..HarnessModelsResultMessage::new()
                    })
                });
            },
        );
        if smallest {
            world.resize((800.0, 600.0));
        }
        open_agent_group(&mut world, "claude");
        let chip = "settings.route.default-claude";
        world.gesture(|app| app.update(|_, tx| tx.scroll_center_in_instant("settings.body", chip)));
        world.gesture(move |app| app.update(move |_, tx| tx.focus(chip.to_owned(), true)));
        tap(&mut world, Key::Text(" ".into()));
        if let Some(typed) = typed {
            world.gesture(|app| {
                app.update(|_, tx| tx.focus("settings.route-picker.filter".to_owned(), true))
            });
            world.gesture(|app| app.type_text(typed));
        }
        snap(&mut world, name, dark);
    }
}

fn settings_route_picker_kinds(dark: bool) {
    let mut world = settings_world(
        dark,
        "delegation",
        "delegation",
        &[],
        |_| {},
        |daemon| {
            delegation_answers(daemon);
            let mut harnesses = attn_testkit::built_in_harnesses();
            let mut agy = harnesses[0].clone();
            agy.id = "agy".into();
            agy.name = "agy".into();
            agy.terminal = None;
            harnesses.push(agy);
            for h in &mut harnesses {
                for adapter in [&mut h.terminal, &mut h.chat].into_iter().flatten() {
                    adapter.offered = true;
                    adapter.options.initial_prompt = true;
                }
            }
            daemon.set_harnesses(harnesses);
        },
    );
    let chip = "settings.route.delegation.builder/default";
    snap(&mut world, "settings-delegation-kinds", dark);
    world.gesture(|app| app.update(|_, tx| tx.scroll_center_in_instant("settings.body", chip)));
    world.gesture(move |app| app.update(move |_, tx| tx.focus(chip.to_owned(), true)));
    tap(&mut world, Key::Text(" ".into()));
    snap(&mut world, "settings-route-picker-terminal", dark);
    tap(&mut world, Key::Tab);
    snap(&mut world, "settings-route-picker-chat", dark);
}
fn route_picker_callers(dark: bool) {
    let settings = |section: &'static str, search: &'static str| {
        move || settings_world(dark, section, search, &[], |_| {}, delegation_answers)
    };
    picker_states(
        dark,
        "agents",
        "settings.route.default-claude",
        Some("settings.body"),
        None,
        move || {
            let mut world = settings("agents", "agents")();
            open_agent_group(&mut world, "claude");
            world
        },
    );
    picker_states(
        dark,
        "delegation-role",
        "settings.route.delegation.builder/default",
        Some("settings.body"),
        None,
        move || {
            let mut world = settings_world(
                dark,
                "delegation",
                "delegation",
                &[],
                |_| {},
                delegation_answers,
            );
            open_builder(&mut world);
            world
        },
    );
    picker_states(
        dark,
        "delegation-alternative",
        "settings.route.delegation.builder/fast",
        Some("settings.body"),
        None,
        move || {
            let mut world = settings_world(
                dark,
                "delegation",
                "delegation",
                &[],
                |_| {},
                delegation_answers,
            );
            open_builder(&mut world);
            world.gesture(|app| {
                app.update(|_, tx| {
                    tx.scroll_center_in_instant(
                        "settings.body",
                        "settings.delegation.alternative.builder/fast",
                    );
                    tx.focus(
                        "settings.delegation.alternative.builder/fast".to_owned(),
                        true,
                    )
                })
            });
            tap(&mut world, Key::Enter);
            world
        },
    );
    picker_states(
        dark,
        "delegation-fallback",
        "settings.route.delegation.fallback",
        Some("settings.body"),
        None,
        move || {
            settings_world(
                dark,
                "delegation",
                "delegation",
                &[],
                |_| {},
                delegation_answers,
            )
        },
    );
    picker_states(
        dark,
        "activity",
        "settings.route.activity",
        Some("settings.body"),
        Some("claude.claude"),
        settings("backgroundAgents", "background agents"),
    );
    picker_states(
        dark,
        "automation",
        "settings.route.automation",
        None,
        Some("claude"),
        move || automation_form(dark),
    );
    picker_states(
        dark,
        "crew-launch",
        "settings.route.crew.chief",
        None,
        Some("claude"),
        move || {
            let mut world = crew_page(dark);
            click(&mut world, Target::key("crew.roster.chief"));
            click(&mut world, Target::key("crew.tab.launch"));
            world
        },
    );
}

fn background_provider_picker(dark: bool) {
    for (state, downs) in [("none", 0), ("ready", 1), ("setup", 2)] {
        let name = format!("picker-activity-provider-{state}");
        if !drawing(&name) {
            continue;
        }
        let mut world = settings_world(
            dark,
            "backgroundAgents",
            "background agents",
            &[],
            |_| {},
            |daemon| {
                let mut list = attn_testkit::built_in_harnesses();
                list[1].terminal.as_mut().unwrap().installation =
                    attn_protocol::HarnessInstallation::Missing;
                list.push(attn_protocol::Harness {
                    id: "opencode".into(),
                    name: "OpenCode".into(),
                    chat: Some(attn_protocol::HarnessAdapter {
                        installation: attn_protocol::HarnessInstallation::Installed,
                        offered: true,
                        options: attn_protocol::HarnessOptions {
                            discovery: true,
                            model_pin: true,
                            effort_pin: true,
                            one_shot: true,
                            ..attn_protocol::HarnessOptions::default()
                        },
                        ..attn_protocol::HarnessAdapter::default()
                    }),
                    ..Default::default()
                });
                daemon.set_harnesses(list);
                serve_marks(daemon);
                let provider = |id: &str, name: &str, status: &str| attn_protocol::ChatProvider {
                    id: id.into(),
                    name: name.into(),
                    kind: id.into(),
                    status: attn_protocol::ChatProviderStatus::from_wire(status),
                    logo: Some(format!("mark-{id}")),
                    sign_in: vec!["terminal".into()],
                    ..attn_protocol::ChatProvider::default()
                };
                daemon.on("chat_providers", move |_| {
                    message(attn_protocol::ChatProvidersResultMessage {
                        agent: "opencode".into(),
                        provider: Some(provider("claude", "Claude", "ready")),
                        success: true,
                        ..attn_protocol::ChatProvidersResultMessage::new()
                    })
                });
                daemon.on("harness_models", |r: &Request| {
                    let model = |provider: &str, id: &str, name: &str, tier: &str| HarnessModel {
                        harness: "opencode".into(),
                        provider: provider.into(),
                        id: format!("{provider}/{id}"),
                        name: name.into(),
                        access: attn_protocol::ModelCapabilitySupport::Unknown,
                        one_shot: attn_protocol::ModelCapabilitySupport::Supported,
                        effort_support: attn_protocol::ModelCapabilitySupport::Supported,
                        effort_levels: ["low", "medium", "high"].map(String::from).to_vec(),
                        tier: Some(attn_protocol::ModelTier::from_wire(tier)),
                        shipped_tier: Some(attn_protocol::ModelTier::from_wire(tier)),
                        tier_source: attn_protocol::ModelTierSource::Shipped,
                        ..HarnessModel::default()
                    };
                    message(HarnessModelsResultMessage {
                        request_id: r["request_id"].as_str().unwrap_or_default().into(),
                        success: true,
                        models: vec![
                            model("claude", "opus", "Opus 5.5", "deep"),
                            model("claude", "sonnet", "Sonnet 5.5", "standard"),
                            model("claude", "haiku", "Haiku 5.5", "light"),
                            model("openai", "gpt-6-luna", "GPT-6 Luna", "light"),
                        ],
                        ..HarnessModelsResultMessage::new()
                    })
                });
            },
        );
        let chip = "settings.route.activity";
        world.gesture(move |app| {
            app.update(move |_, tx| tx.scroll_center_in_instant("settings.body", chip))
        });
        world.gesture(move |app| app.update(move |_, tx| tx.focus(chip.to_owned(), true)));
        tap(&mut world, Key::Text(" ".into()));
        world.settle();
        for _ in 0..downs {
            tap(&mut world, Key::Down);
        }
        snap(&mut world, &name, dark);
    }
}

fn open_agent_group(world: &mut World, agent: &str) {
    let toggle = format!("settings.agent.{agent}.toggle");
    if !world
        .screen()
        .get(Target::key(toggle.clone()))
        .is("expanded")
    {
        click(world, Target::key(toggle));
    }
}

const PICKER_LONG_MODEL: &str =
    "anthropic.claude-opus-5-5-20261101-v1:0-with-extended-thinking-eu-north-1";

fn picker_states(
    dark: bool,
    caller: &str,
    chip: &'static str,
    body: Option<&'static str>,
    harness: Option<&'static str>,
    world: impl Fn() -> World,
) {
    let states = ["closed", "open", "models", "effort", "search", "typed-id"];
    for state in states {
        let name = format!("picker-{caller}-{state}");
        if !drawing(&name) {
            continue;
        }
        let mut world = world();
        picker_models(&world.daemon);
        if let Some(body) = body {
            world.gesture(move |app| {
                app.update(move |_, tx| tx.scroll_center_in_instant(body, chip))
            });
        }
        world.gesture(move |app| app.update(move |_, tx| tx.focus(chip.to_owned(), true)));
        if state != "closed" {
            tap(&mut world, Key::Text(" ".into()));
        }
        if matches!(state, "models" | "effort") {
            let source = harness
                .map(|h| Target::key(format!("settings.route-picker.source.{h}")))
                .filter(|target| world.screen().find(target.clone()).is_some());
            if let Some(target) = source {
                click(&mut world, target);
            }
            tap(&mut world, Key::Down);
        }
        if state == "effort" {
            tap(&mut world, Key::Right);
        }
        match state {
            "search" => world.gesture(|app| app.type_text("son")),
            "typed-id" => world.gesture(|app| app.type_text(PICKER_LONG_MODEL)),
            _ => {}
        }
        snap(&mut world, &name, dark);
    }
}

fn picker_models(daemon: &Daemon) {
    daemon.on("harness_models", |r: &Request| {
        let model = |id: &str, name: &str, tier: &str| HarnessModel {
            harness: "claude".into(),
            id: id.into(),
            name: name.into(),
            access: attn_protocol::ModelCapabilitySupport::Unknown,
            effort_support: attn_protocol::ModelCapabilitySupport::Supported,
            effort_levels: ["low", "medium", "high"].map(String::from).to_vec(),
            default_effort: Some("medium".into()),
            tier: Some(attn_protocol::ModelTier::from_wire(tier)),
            shipped_tier: Some(attn_protocol::ModelTier::from_wire(tier)),
            tier_source: attn_protocol::ModelTierSource::Shipped,
            ..HarnessModel::default()
        };
        message(HarnessModelsResultMessage {
            request_id: r["request_id"].as_str().unwrap_or_default().into(),
            success: true,
            models: vec![
                model("opus", "Opus 5.5", "deep"),
                model("sonnet", "Sonnet 5.5", "standard"),
                model(PICKER_LONG_MODEL, PICKER_LONG_MODEL, "deep"),
            ],
            ..HarnessModelsResultMessage::new()
        })
    });
}

fn settings_approvals(dark: bool) {
    let mut world = settings_world(
        dark,
        "approvals",
        "approvals",
        &[("chat_agents_enabled", "true")],
        |state| {
            state.sessions.get_or_insert_default().push(Session {
                agent: "opencode".into(),
                label: "Chat about the parser".into(),
                ..session("chat", "idle")
            })
        },
        |daemon| {
            answering_rules(
                daemon,
                json!([
                    approval_rule("rule-1", "git push origin *", "session", "chat"),
                    approval_rule("rule-2", "cargo test *", "always", "chat-gone"),
                    {"id": "rule-3", "tool": "WebFetch", "pattern": "forum.zfs-tuning.example",
                     "scope": "always", "made_in": "chat", "made_at": "2026-12-19T16:40:00Z"},
                    {"id": "rule-4", "tool": "Edit", "pattern": "", "scope": "session",
                     "made_in": "chat", "made_at": "2026-12-20T11:02:00Z"},
                ]),
            )
        },
    );
    world.settle();
    snap(&mut world, "settings-approvals", dark);
}

fn settings_page_states(dark: bool) {
    settings_refused(
        dark,
        "desktop",
        "files",
        "projects_directory",
        "/Users/someone/プロジェクト",
    );
    settings_refused(
        dark,
        "hygiene",
        "attention queue",
        "auto_settle_arm_seconds",
        "9999",
    );
    settings_bottom(dark, "desktop", "files");
    settings_refused(
        dark,
        "backgroundAgents",
        "background agents",
        "activity.intervals#watching",
        "45",
    );
    settings_bottom(dark, "backgroundAgents", "background agents");
    let mut world = settings_world(
        dark,
        "hygiene",
        "attention queue",
        &[],
        |state| {
            state.repos = Some(
                [
                    "acme/api",
                    "acme/a-repository-with-a-very-long-name-for-its-organisation",
                ]
                .into_iter()
                .map(|repo| attn_protocol::RepoState {
                    repo: repo.into(),
                    muted: true,
                    collapsed: false,
                })
                .collect(),
            );
            state.authors = Some(vec![attn_protocol::AuthorState {
                author: "dependabot".into(),
                muted: true,
            }]);
        },
        |_| {},
    );
    world.gesture(|app| app.update(|_, tx| tx.scroll_to_bottom_instant("settings.body")));
    snap(&mut world, "settings-hygiene-muted", dark);
    settings_bottom(dark, "hygiene", "attention queue");
    let mut world = settings_world(
        dark,
        "updates",
        "updates",
        &[
            ("update_install_kind", "release_app"),
            ("update_current_version", "0.13.0"),
            ("update_current_commit", "abcdef1234567"),
            (
                "update_check_error",
                "the release feed at https://example.com/releases/latest.json did not answer",
            ),
        ],
        |_| {},
        |daemon| {
            daemon.on("start_update", |_| {
                message(attn_protocol::StartUpdateResultMessage {
                    success: false,
                    error: Some("the build failed: see /tmp/run-1.log".into()),
                    ..attn_protocol::StartUpdateResultMessage::new()
                })
            });
        },
    );
    click(&mut world, Target::key("settings.updates.start"));
    snap(&mut world, "settings-updates-refused", dark);
    let mut world = settings_world(
        dark,
        "updates",
        "updates",
        &[("update_install_kind", "source")],
        |_| {},
        |_| {},
    );
    snap(&mut world, "settings-updates-source", dark);
    let mut world = settings_world(
        dark,
        "connectivity",
        "github",
        &[],
        |state| state.github_hosts = Some(Vec::new()),
        |_| {},
    );
    snap(&mut world, "settings-connectivity-empty", dark);
}

fn settings_missing_states(dark: bool) {
    let mut world = settings_world(
        dark,
        "senders",
        "senders",
        &[],
        |_| {},
        |daemon| {
            daemon.on("senders_get", |_: &Request| {
                message(attn_protocol::SendersUpdatedMessage {
                    senders: Vec::new(),
                    ..attn_protocol::SendersUpdatedMessage::new()
                })
            });
        },
    );
    snap(&mut world, "settings-senders-empty", dark);

    let mut world = settings_world(
        dark,
        "eventBus",
        "event bus",
        &[],
        |_| {},
        |daemon| {
            daemon.on("bus_status_get", |r: &Request| {
                message(BusStatusResultMessage {
                    request_id: r["request_id"].as_str().unwrap_or_default().into(),
                    success: true,
                    ..BusStatusResultMessage::new()
                })
            });
        },
    );
    snap(&mut world, "settings-eventBus-empty", dark);

    let mut world = settings_world(
        dark,
        "eventBus",
        "event bus",
        &[],
        |_| {},
        |daemon| {
            daemon.on("bus_status_get", |r: &Request| {
                message(BusStatusResultMessage {
                    request_id: r["request_id"].as_str().unwrap_or_default().into(),
                    success: false,
                    error: Some("reading the event log failed: database is locked".into()),
                    ..BusStatusResultMessage::new()
                })
            });
        },
    );
    snap(&mut world, "settings-eventBus-failed", dark);

    let mut world = settings_world(
        dark,
        "backgroundTasks",
        "task runner",
        &[],
        |_| {},
        |daemon| {
            daemon.on("task_list", |r: &Request| {
                message(attn_protocol::TaskListResultMessage {
                    request_id: r["request_id"].as_str().unwrap_or_default().into(),
                    success: false,
                    error: Some("reading the task queue failed: database is locked".into()),
                    ..attn_protocol::TaskListResultMessage::new()
                })
            });
        },
    );
    snap(&mut world, "settings-backgroundTasks-failed", dark);

    for (section, search) in [
        ("models", "models"),
        ("backgroundAgents", "background agents"),
    ] {
        let mut world = settings_world(
            dark,
            section,
            search,
            &[],
            |_| {},
            |daemon| {
                daemon.on("delegation_preferences_get", |r: &Request| {
                    message(DelegationPreferencesResultMessage {
                        request_id: r["request_id"].as_str().unwrap_or_default().into(),
                        success: false,
                        error: Some(
                            "reading delegation preferences failed: the daemon is restarting"
                                .into(),
                        ),
                        ..DelegationPreferencesResultMessage::new()
                    })
                });
            },
        );
        snap(&mut world, &format!("settings-{section}-failed"), dark);
    }

    let mut world = settings_world(
        dark,
        "plugins",
        "plugins",
        &[],
        |_| {},
        |daemon| {
            daemon.on("list_plugins", |_: &Request| {
                message(attn_protocol::PluginsUpdatedMessage::new())
            });
            daemon.on("install_plugin", |_: &Request| {
                message(attn_protocol::PluginActionResultMessage {
                    action: "install".into(),
                    success: false,
                    error: Some(
                        "clone failed: repository git@host:team/missing.git not found".into(),
                    ),
                    ..attn_protocol::PluginActionResultMessage::new()
                })
            });
        },
    );
    click(&mut world, Target::key("settings.plugins.source"));
    world.gesture(|app| app.type_text("git@host:team/missing.git"));
    click(&mut world, Target::key("settings.plugins.install"));
    snap(&mut world, "settings-plugins-refused", dark);

    let mut world = settings_world(
        dark,
        "machines",
        "machines",
        &[],
        |_| {},
        |daemon| {
            daemon.on("add_outpost", |_: &Request| {
                json!({"event": "command_error", "cmd": "add_outpost", "success": false, "error": "Address studio:2200 is already paired"})
            });
        },
    );
    click(&mut world, Target::key("settings.machines.name"));
    world.gesture(|app| app.type_text("studio"));
    click(&mut world, Target::key("settings.machines.destination"));
    world.gesture(|app| app.type_text("studio:2200"));
    click(&mut world, Target::key("settings.machines.submit"));
    snap(&mut world, "settings-machines-refused", dark);

    let mut world = settings_world(
        dark,
        "analytics",
        "analytics",
        &[("analytics.enabled", "true")],
        |_| {},
        |daemon| {
            daemon.on("list_analytics_records", |r: &Request| {
                message(attn_protocol::ListAnalyticsRecordsResultMessage {
                    request_id: r["request_id"].as_str().unwrap_or_default().into(),
                    success: false,
                    error: Some("reading the analytics outbox failed: database is locked".into()),
                    ..attn_protocol::ListAnalyticsRecordsResultMessage::new()
                })
            });
        },
    );
    click(&mut world, Target::key("settings.analytics.views.all"));
    snap(&mut world, "settings-analytics-records-failed", dark);
}

fn settings_smallest_page(
    dark: bool,
    section: &str,
    search: &str,
    settings: &[(&str, &str)],
    change: impl FnOnce(&mut InitialStateMessage),
    answer: impl FnOnce(&Daemon),
) {
    let mut all = vec![("uiScale", "1.5")];
    all.extend_from_slice(settings);
    let mut world = settings_world(dark, section, search, &all, change, answer);
    world.resize((800.0, 600.0));
    snap(&mut world, &format!("settings-smallest-{section}"), dark);
    world.gesture(|app| app.update(|_, tx| tx.scroll_to_bottom_instant("settings.body")));
    snap(
        &mut world,
        &format!("settings-smallest-{section}-bottom"),
        dark,
    );
}

fn populated_tasks(daemon: &Daemon) {
    daemon.on("task_list", |r: &Request| {
        let task = |id: &str, state: &str, error: Option<&str>| attn_protocol::Task {
            id: id.into(),
            kind: "session_activity".into(),
            subject: format!("engineering-observability-staging-builder-session-{id}"),
            state: state.into(),
            attempts: 12,
            next_attempt_at: "2026-11-20T09:00:00Z".into(),
            created_at: "2026-11-20T08:00:00Z".into(),
            updated_at: "2026-11-20T08:30:00Z".into(),
            last_error: error.map(str::to_owned),
            last_diagnostic: error.map(|_| {
                "stderr: authentication failed for https://api.example.com/v1/sessions: token expired"
                    .to_owned()
            }),
        };
        message(attn_protocol::TaskListResultMessage {
            request_id: r["request_id"].as_str().unwrap_or_default().into(),
            success: true,
            tasks: Some(vec![
                task(
                    "1",
                    "dead",
                    Some(
                        "The agent process exited with status 2 after the provider refused its credentials three times in a row.",
                    ),
                ),
                task("2", "running", None),
                task("3", "queued", None),
            ]),
            ..attn_protocol::TaskListResultMessage::new()
        })
    });
}

fn settings_smallest_pages(dark: bool) {
    settings_smallest_page(
        dark,
        "agents",
        "agents",
        &[(
            "default_terminal_model_claude",
            "anthropic.claude-opus-5-5-20261101-v1:0-with-extended-thinking-eu-north-1",
        )],
        |_| {},
        |daemon| {
            let mut list = attn_testkit::built_in_harnesses();
            list[0].terminal.as_mut().unwrap().installation =
                attn_protocol::HarnessInstallation::Checking;
            list[1].terminal.as_mut().unwrap().installation =
                attn_protocol::HarnessInstallation::Missing;
            list.push(Harness {
                id: "snipe".into(),
                name: "Engineering observability staging review agent with a long name".into(),
                terminal: Some(attn_protocol::HarnessAdapter {
                    installation: attn_protocol::HarnessInstallation::Installed,
                    offered: true,
                    options: attn_protocol::HarnessOptions {
                        initial_prompt: true,
                        model_pin: true,
                        effort_pin: true,
                        discovery: true,
                        ..attn_protocol::HarnessOptions::default()
                    },
                    ..attn_protocol::HarnessAdapter::default()
                }),
                ..Harness::default()
            });
            daemon.set_harnesses(list);
        },
    );
    settings_smallest_page(
        dark,
        "machines",
        "machines",
        &[],
        |state| {
            state.outposts = Some(vec![attn_protocol::OutpostInfo {
                id: "outpost-1".into(),
                name: "engineering-observability-staging-builder".into(),
                destination: "deploy-automation@builder-07.eu-north-1.internal.example.com".into(),
                state: attn_protocol::OutpostState::from_wire("error"),
                reach: attn_protocol::OutpostReach::Unreachable,
                state_since: "2026-11-12T08:00:00Z".into(),
                last_error: Some("ssh: connect to host builder-07.eu-north-1.internal.example.com port 22: Connection timed out after 30 seconds while the daemon was still pairing".into()),
                ..attn_protocol::OutpostInfo::default()
            }]);
        },
        |_| {},
    );
    settings_smallest_page(
        dark,
        "eventBus",
        "event bus",
        &[],
        |_| {},
        |daemon| {
            daemon.on("bus_status_get", |r: &Request| {
                message(crowded_bus(
                    r["request_id"].as_str().unwrap_or_default().into(),
                ))
            });
        },
    );
    settings_smallest_page(
        dark,
        "backgroundTasks",
        "task runner",
        &[],
        |_| {},
        populated_tasks,
    );
    settings_smallest_page(
        dark,
        "senders",
        "senders",
        &[("external_mcp_enabled", "true")],
        |_| {},
        |daemon| {
            daemon.on("senders_get", |_: &Request| {
                let sender = |id: &str, name: &str, kind: Option<&str>, used: Option<&str>| {
                    attn_protocol::PairedSender {
                        id: id.into(),
                        name: name.into(),
                        kind: kind.map(attn_protocol::ClientKind::from_wire),
                        created_at: "2026-11-01T09:00:00Z".into(),
                        last_used_at: used.map(str::to_owned),
                    }
                };
                message(attn_protocol::SendersUpdatedMessage {
                    senders: vec![
                        sender(
                            "s1",
                            "engineering-observability-staging-deploy-bot",
                            None,
                            Some("2026-11-19T17:45:00Z"),
                        ),
                        sender("s2", "claude-code", Some("mcp"), None),
                    ],
                    mcp_url: Some("http://127.0.0.1:9849/v1/mcp".into()),
                    ..attn_protocol::SendersUpdatedMessage::new()
                })
            });
        },
    );
    {
        let mut phones = settings_world(
            dark,
            "phones",
            "phones",
            &[("uiScale", "1.5"), ("phone_access_enabled", "true")],
            |_| {},
            |daemon| {
                daemon.on("phones_get", |_: &Request| {
                    let phone =
                        |device: &str, name: &str, connected: bool| attn_protocol::PhonePairing {
                            device_id: device.into(),
                            profile_id: ProfileID::new(PROFILE),
                            name: name.into(),
                            created_at: "2026-11-02T10:00:00Z".into(),
                            last_seen_at: "2026-11-18T21:10:00Z".into(),
                            connected,
                            ..attn_protocol::PhonePairing::default()
                        };
                    message(PhonesUpdatedMessage {
                        link: PhoneLink {
                            state: attn_protocol::PhoneLinkState::Connected,
                            cloud_url: "https://cloud.attn.codes".into(),
                            ..PhoneLink::default()
                        },
                        pairings: vec![
                            phone(
                                "d1",
                                "Alexandra Konstantinopoulou’s iPhone 17 Pro Max",
                                false,
                            ),
                            phone("d2", "iPad", true),
                        ],
                        ..PhonesUpdatedMessage::new()
                    })
                });
            },
        );
        phones.resize((800.0, 600.0));
        snap(&mut phones, "settings-smallest-phones", dark);
        let first_phone = format!("settings.phone.{PROFILE}.d1");
        phones.gesture(|app| {
            app.update(|_, tx| tx.scroll_center_in_instant("settings.body", &first_phone))
        });
        snap(&mut phones, "settings-smallest-phones-paired", dark);
        phones.gesture(|app| app.update(|_, tx| tx.scroll_to_bottom_instant("settings.body")));
        snap(&mut phones, "settings-smallest-phones-bottom", dark);
    }
    settings_smallest_page(dark, "plugins", "plugins", &[], |_| {}, failing_plugin);
    settings_smallest_page(
        dark,
        "models",
        "models",
        &[(
            "model_tier_overrides",
            r#"[{"harness":"codex","model":"openrouter/gpt-5.1-codex-max-preview-2026-09-30-with-extended-context","tier":"deep"}]"#,
        )],
        |_| {},
        |daemon| {
            let mut list = attn_testkit::built_in_harnesses();
            list.push(Harness {
                id: "plug".into(),
                name: "Build `東京` _staging_ *driver*".into(),
                terminal: Some(attn_protocol::HarnessAdapter {
                    installation: attn_protocol::HarnessInstallation::Installed,
                    offered: true,
                    options: attn_protocol::HarnessOptions {
                        initial_prompt: true,
                        model_pin: true,
                        effort_pin: true,
                        discovery: true,
                        ..attn_protocol::HarnessOptions::default()
                    },
                    ..attn_protocol::HarnessAdapter::default()
                }),
                ..Harness::default()
            });
            daemon.set_harnesses(list);
            daemon.on("harness_models", |r: &Request| {
                let request_id: String = r["request_id"].as_str().unwrap_or_default().into();
                if r["harness"] == "plug" {
                    return message(HarnessModelsResultMessage {
                        request_id,
                        success: true,
                        models: vec![HarnessModel {
                            harness: "plug".into(),
                            id: "driver-1".into(),
                            name: "Driver 1".into(),
                            access: attn_protocol::ModelCapabilitySupport::Unknown,
                            effort_support: attn_protocol::ModelCapabilitySupport::Unsupported,
                            tier_source: attn_protocol::ModelTierSource::None,
                            ..HarnessModel::default()
                        }],
                        ..HarnessModelsResultMessage::new()
                    });
                }
                if r["harness"] == "codex" {
                    return message(HarnessModelsResultMessage {
                        request_id,
                        success: false,
                        error: Some("codex models: exec: /opt/agents/codex-`canary`: executable file not found in $PATH while listing the provider catalog".into()),
                        ..HarnessModelsResultMessage::new()
                    });
                }
                message(HarnessModelsResultMessage {
                    request_id,
                    success: true,
                    models: vec![HarnessModel {
                        harness: "claude".into(),
                        provider: "bedrock-eu-north-1".into(),
                        id: "anthropic.claude-opus-5-5-20261101-v1:0-with-extended-thinking".into(),
                        name: "Claude Opus 5.5 with extended thinking (Bedrock, EU North)".into(),
                        access: attn_protocol::ModelCapabilitySupport::Unknown,
                        effort_support: attn_protocol::ModelCapabilitySupport::Unsupported,
                        tier_source: attn_protocol::ModelTierSource::None,
                        ..HarnessModel::default()
                    }],
                    ..HarnessModelsResultMessage::new()
                })
            });
        },
    );
}

fn settings_event_bus(dark: bool) {
    settings_section(dark, "eventBus", "event bus", &[], |daemon| {
        daemon.on("bus_status_get", |r: &Request| {
            message(crowded_bus(
                r["request_id"].as_str().unwrap_or_default().into(),
            ))
        });
    });
}

fn crowded_bus(request_id: String) -> BusStatusResultMessage {
    let producer =
        |name: &str, events: i64, share: f64, surging: bool| attn_protocol::BusProducerStatus {
            name: name.into(),
            events,
            share,
            subjects: events / 40,
            recent_per_hour: if surging { 18_432.5 } else { 112.0 },
            baseline_per_hour: 96.25,
            surging,
            ..attn_protocol::BusProducerStatus::default()
        };
    let consumer = |name: &str, filter: &str| BusConsumerStatus {
        name: name.into(),
        cursor: 1_048_000,
        filter: filter.into(),
        enabled: true,
        live: true,
        updated_at: "2026-08-10T19:00:00Z".into(),
        ..BusConsumerStatus::default()
    };
    BusStatusResultMessage {
        request_id,
        success: true,
        earliest: 1_048_576,
        head: 1_049_000,
        rows: 1_048_576_000,
        bytes: 987_654_321_000,
        oldest_at: "2025-08-02T10:24:55Z".into(),
        newest_at: "2026-08-10T19:28:01Z".into(),
        delivering: true,
        retention_seconds: 365.0 * 86400.0,
        recent_window_seconds: 3600.0,
        baseline_window_seconds: 86400.0,
        surge_rate_per_hour: 1000.0,
        pin_alarm_seconds: 3600.0,
        health: vec![
            attn_protocol::BusHealthEntry {
                level: "error".into(),
                message: "Consumer engineering-observability-staging-notifier has pinned 1.2 GB of the log for 3 days; retention cannot trim below its cursor".into(),
                ..attn_protocol::BusHealthEntry::default()
            },
            attn_protocol::BusHealthEntry {
                level: "warning".into(),
                message: "session.state.changed published 18,432 events in the last hour against a usual 96".into(),
                ..attn_protocol::BusHealthEntry::default()
            },
        ],
        producers: vec![
            producer("session.state.changed.across.every.profile.and.outpost", 1_048_000_000, 0.62, true),
            producer("garden.seed.note.added", 210_000_000, 0.2, false),
            producer("pr.review.thread.updated", 105_000_000, 0.1, false),
            producer("notebook.sync.conflict.resolved", 2_000_000, 0.002, false),
            producer("outpost.reach.changed", 1_000_000, 0.001, false),
        ],
        consumers: vec![
            BusConsumerStatus {
                lag: 1_048_576,
                oldest_unread_at: "2026-08-07T19:00:00Z".into(),
                holds_retention_floor: true,
                pin_alarm: true,
                pinned_bytes: 1_234_567_890,
                ..consumer("engineering-observability-staging-notifier", "session.state.changed.across.every.profile.and.outpost")
            },
            BusConsumerStatus { enabled: false, ..consumer("ticketwatch", "pr.*") },
            BusConsumerStatus { stalled: "handler returned: connection refused by https://hooks.example.com/attn".into(), ..consumer("webhook-relay", "") },
            BusConsumerStatus { live: false, ..consumer("projections", "session.*") },
        ],
        ..BusStatusResultMessage::new()
    }
}

fn ledger(dark: bool) {
    let daemon = scripted().state(initial(dark, document_tile("m", "/repo/plan.md"), vec![]));
    daemon.on("session_list", |r: &Request| {
        message(SessionListResultMessage {
            request_id: r["request_id"].as_str().unwrap().into(),
            success: true,
            result: Some(SessionListResult::default()),
            ..SessionListResultMessage::new()
        })
    });
    let mut world = start(daemon);
    press(&mut world, Action::SessionsOpen);
    snap(&mut world, "ledger", dark);
}

fn ledger_seeded(dark: bool) {
    let mut world = ledger_seeded_world(dark, false);
    snap(&mut world, "ledger-seeded", dark);
    click(&mut world, Target::key("ledger.row.s1.more"));
    snap(&mut world, "ledger-menu", dark);
    world.gesture(|app| app.press("escape"));
    click(&mut world, Target::key("ledger.keys"));
    snap(&mut world, "ledger-keys", dark);
}

fn ledger_smallest(dark: bool) {
    let mut world = ledger_seeded_world(dark, true);
    snap(&mut world, "ledger-smallest", dark);
}

fn ledger_failed(dark: bool) {
    let daemon = scripted().state(initial(dark, document_tile("m", "/repo/plan.md"), vec![]));
    daemon.on("session_list", |r: &Request| {
        message(SessionListResultMessage {
            request_id: r["request_id"].as_str().unwrap().into(),
            success: false,
            error: Some("session_list failed: database is locked".into()),
            ..SessionListResultMessage::new()
        })
    });
    let mut world = start(daemon);
    press(&mut world, Action::SessionsOpen);
    snap(&mut world, "ledger-failed", dark);
}

fn ledger_seeded_world(dark: bool, smallest: bool) -> World {
    let tended = Seed {
        claimed: true,
        tender: Some(PartyView {
            name: "reviewer".into(),
            r#ref: attn_protocol::PartyRef::new("session:s1"),
            session_id: Some(attn_protocol::SessionID::new("s1")),
        }),
        ..seed("s-one", "Colors in one place", "growing", None)
    };
    let mut state = initial(dark, document_tile("m", "/repo/plan.md"), vec![tended]);
    if smallest && let Some(settings) = state.settings.as_mut() {
        settings.insert("uiScale".into(), "1.5".into());
    }
    let daemon = scripted().state(state);
    let entry = |id: &str, label: &str, state: &str, seen: &str| SessionLedgerEntry {
        id: attn_protocol::SessionID::new(id),
        label: label.into(),
        agent: "claude".into(),
        directory: format!("/home/me/projects/{label}").into(),
        profile_id: ProfileID::new(PROFILE),
        profile_name: "Work".into(),
        state: attn_protocol::SessionState::from_wire(state),
        last_seen: seen.into(),
        ..SessionLedgerEntry::default()
    };
    let entries = vec![
        entry("s0", "builder", "working", "2026-11-17T09:00:00Z"),
        SessionLedgerEntry {
            usage: Some(SessionUsage {
                total_tokens: 6_483,
                models: vec![model_usage(
                    "agent",
                    SessionUsageModel {
                        input_tokens: 6_000,
                        output_tokens: 483,
                        total_tokens: 6_483,
                        ..SessionUsageModel::default()
                    },
                )],
                ..SessionUsage::default()
            }),
            ..entry("s1", "reviewer", "waiting_input", "2026-11-17T08:58:00Z")
        },
        entry("s4", "docs", "idle", "2026-11-17T08:40:00Z"),
        entry(
            "s5",
            "observability-dashboard-migration-for-international-engineering",
            "working",
            "2026-11-17T08:30:00Z",
        ),
        SessionLedgerEntry {
            closed_at: Some("2026-11-17T07:00:00Z".into()),
            closed_by: Some("user".into()),
            ..entry("gone", "old run", "idle", "2026-11-17T07:00:00Z")
        },
    ];
    daemon.on("session_list", move |r: &Request| {
        message(SessionListResultMessage {
            request_id: r["request_id"].as_str().unwrap().into(),
            success: true,
            result: Some(SessionListResult {
                entries: entries.clone(),
                ..SessionListResult::default()
            }),
            ..SessionListResultMessage::new()
        })
    });
    let mut world = start(daemon);
    if smallest {
        world.resize((800.0, 600.0));
    }
    press(&mut world, Action::SessionsOpen);
    click(&mut world, Target::key("ledger.row.s1"));
    world
}

fn ledger_worktrees(dark: bool) {
    let daemon = scripted().state(initial(dark, document_tile("m", "/repo/plan.md"), vec![]));
    daemon.on("session_list", |r: &Request| {
        message(SessionListResultMessage {
            request_id: r["request_id"].as_str().unwrap().into(),
            success: true,
            result: Some(SessionListResult::default()),
            ..SessionListResultMessage::new()
        })
    });
    daemon.on("worktree_list", |r: &Request| {
        message(WorktreeListResultEvent {
            request_id: r["request_id"].as_str().map(str::to_owned),
            success: true,
            worktree_list_result: WorktreeListResult::default(),
            ..WorktreeListResultEvent::new()
        })
    });
    let mut world = start(daemon);
    press(&mut world, Action::SessionsOpen);
    click(&mut world, Target::key("ledger.tab.worktrees"));
    snap(&mut world, "ledger-worktrees", dark);
}

fn chief_setup(dark: bool) {
    let mut state = initial(dark, document_tile("m", "/repo/plan.md"), vec![]);
    state.crew = Some(vec![CrewMember {
        id: "chief-key".into(),
        name: "Captain".into(),
        chief: Some(true),
        profile_id: ProfileID::new(PROFILE),
        revision: 1,
        resolved_agent: "claude".into(),
        ..CrewMember::default()
    }]);
    if let Some(settings) = state.settings.as_mut() {
        for (key, value) in [
            ("new_session_agent", "claude"),
            ("queue_mode_enabled", "true"),
            ("notebook.root.effective", "/home/me/attn-notebook"),
        ] {
            settings.insert(key.into(), value.into());
        }
    }
    let daemon = scripted().state(state);
    daemon.set_harnesses(attn_testkit::built_in_harnesses());
    daemon.on("harness_models", |r: &Request| {
        let model = |id: &str, name: &str, tier: &str| HarnessModel {
            harness: "claude".into(),
            id: id.into(),
            name: name.into(),
            access: attn_protocol::ModelCapabilitySupport::Unknown,
            effort_support: attn_protocol::ModelCapabilitySupport::Supported,
            effort_levels: ["low", "medium", "high"].map(String::from).to_vec(),
            tier: Some(attn_protocol::ModelTier::from_wire(tier)),
            shipped_tier: Some(attn_protocol::ModelTier::from_wire(tier)),
            tier_source: attn_protocol::ModelTierSource::Shipped,
            ..HarnessModel::default()
        };
        message(HarnessModelsResultMessage {
            request_id: r["request_id"].as_str().unwrap_or_default().into(),
            success: true,
            models: vec![
                model("opus", "Opus 5.5", "deep"),
                model("sonnet", "Sonnet 5.5", "standard"),
            ],
            tier_defaults: attn_protocol::TierDefaults {
                deep: Some("opus".into()),
                standard: Some("sonnet".into()),
                light: None,
            },
            ..HarnessModelsResultMessage::new()
        })
    });
    let mut world = World::start_sized(daemon, window());
    world.settle();
    click(&mut world, Target::key("chief-slot"));
    snap(&mut world, "chief-setup", dark);
}

fn asks_labels(dark: bool) {
    let seeds = vec![seed("s-7k3f9m", "Colors in one place", "growing", None)];
    let mut state = initial(dark, document_tile("m", "/repo/plan.md"), seeds);
    let prose = "Read [the plan](plan.md) and [the notes](https://example.com/notes) on s-7k3f9m.\n\n\
                 ```sh\nmake check\n```\n\nThen list what it left:\n\n```bash\nls -la\n```\n";
    state.asks = Some(vec![Ask {
        id: "a-ship".into(),
        session_id: attn_protocol::SessionID::new("s1"),
        subject: "Ship the colors".into(),
        base_dir: "/repo".into(),
        created_at: "2026-11-17T09:00:00Z".into(),
        parts: vec![
            AskPart {
                markdown: Some(prose.into()),
                ..AskPart::default()
            },
            AskPart {
                question: Some(AskQuestion {
                    key: "q1".into(),
                    kind: attn_protocol::AskQuestionKind::Text,
                    prompt: "Ship it?".into(),
                    ..AskQuestion::default()
                }),
                ..AskPart::default()
            },
        ],
        references: Some(vec![attn_protocol::AskReference {
            kind: attn_protocol::AskReferenceKind::File,
            text: "plan.md".into(),
            host: None,
            path: "/repo/plan.md".into(),
            line: 1,
        }]),
        ..Ask::default()
    }]);
    let mut world = start(scripted().state(state));
    press(&mut world, Action::DockAsks);
    let mac = attn_testkit::mac();
    world.gesture(|app| {
        app.hold(rune::Mods {
            cmd: true,
            logo: mac,
            ctrl: !mac,
            shift: !mac,
            ..rune::Mods::default()
        })
    });
    press(&mut world, Action::TerminalLabelIds);
    snap(&mut world, "asks-labels", dark);
}

fn asks(dark: bool) {
    let mut state = initial(dark, document_tile("m", "/repo/plan.md"), vec![]);
    state.asks = Some(vec![Ask {
        id: "a-cache".into(),
        session_id: attn_protocol::SessionID::new("s1"),
        subject: "Cache store".into(),
        base_dir: "/repo".into(),
        created_at: "2026-11-17T09:00:00Z".into(),
        parts: vec![
            AskPart {
                markdown: Some("Deploys empty the cache.".into()),
                ..AskPart::default()
            },
            AskPart {
                question: Some(AskQuestion {
                    key: "q1".into(),
                    kind: attn_protocol::AskQuestionKind::Text,
                    prompt: "What should the banner say?".into(),
                    ..AskQuestion::default()
                }),
                ..AskPart::default()
            },
        ],
        ..Ask::default()
    }]);
    let mut world = start(scripted().state(state));
    press(&mut world, Action::DockAsks);
    snap(&mut world, "asks", dark);
}

fn asks_diagram(dark: bool) {
    let mut state = initial(dark, document_tile("m", "/repo/plan.md"), vec![]);
    state.asks = Some(vec![Ask {
        id: "a-rollout".into(),
        session_id: attn_protocol::SessionID::new("s1"),
        subject: "Policy rollout".into(),
        base_dir: "/repo".into(),
        created_at: "2026-11-17T09:00:00Z".into(),
        parts: vec![AskPart {
            markdown: Some(
                "```mermaid
flowchart TD
  M[You merge #397]:::human --> A[Deny Admin applies policy-staging.json]:::human
  A --> B[Oscar runs check-staging.sh, posts log on #397]:::human
  B -->|C2 and PROBE pass| C[Deny Admin applies policy-prod.json]:::human
  B -->|fail| D[D3 fallback: your call]:::risk
  B -->|PROBE pass| E[Child 2 PR may merge]:::ok
  classDef human fill:#89b4fa,stroke:#89b4fa,color:#1e1e2e
  classDef ok fill:#a6e3a1,stroke:#a6e3a1,color:#1e1e2e
  classDef risk fill:#f38ba8,stroke:#f38ba8,color:#1e1e2e
```"
                .into(),
            ),
            ..AskPart::default()
        }],
        ..Ask::default()
    }]);
    let mut world = start(scripted().state(state));
    press(&mut world, Action::DockAsks);
    snap(&mut world, "asks-diagram", dark);
}

fn asks_commands(dark: bool) {
    let mut state = initial(dark, document_tile("m", "/repo/plan.md"), vec![]);
    state.asks = Some(vec![Ask {
        id: "a-shop".into(),
        session_id: attn_protocol::SessionID::new("s1"),
        subject: "Check the shop".into(),
        base_dir: "/repo".into(),
        created_at: "2026-11-17T09:00:00Z".into(),
        parts: vec![
            AskPart {
                markdown: Some(
                    "Run the checks:\n\n```sh\nmake check\n```\n\n1. Look at the failing test:\n\n   ```bash\n   go test ./shop -run TestCart\n   ```\n\n2. Then tell me what you see.\n\n> If it is the cache again:\n>\n> ```sh\n> make clean-cache\n> ```\n"
                        .into(),
                ),
                ..AskPart::default()
            },
            AskPart {
                question: Some(AskQuestion {
                    key: "q1".into(),
                    kind: attn_protocol::AskQuestionKind::Text,
                    prompt: "What failed?".into(),
                    ..AskQuestion::default()
                }),
                ..AskPart::default()
            },
        ],
        ..Ask::default()
    }]);
    let mut world = start(scripted().state(state));
    press(&mut world, Action::DockAsks);
    snap(&mut world, "asks-commands", dark);
}

fn asks_alerts_and_folds(dark: bool) {
    let markdown = "\
> [!NOTE]
> The export runs at `02:00` and takes four minutes.

> [!WARNING]
> Two hosts still run the old build.

> A plain quote, with a [link](https://example.com).

<details>
<summary>What the export writes</summary>

One file for each day, named after it.

</details>

<details open>
<summary>Which hosts are behind</summary>

- `studio`
- `attic`

</details>
";
    let mut state = initial(dark, document_tile("m", "/repo/plan.md"), vec![]);
    state.asks = Some(vec![Ask {
        id: "a-alerts".into(),
        session_id: attn_protocol::SessionID::new("s1"),
        subject: "Nightly export".into(),
        base_dir: "/repo".into(),
        created_at: "2026-11-17T09:00:00Z".into(),
        parts: vec![AskPart {
            markdown: Some(markdown.into()),
            ..AskPart::default()
        }],
        ..Ask::default()
    }]);
    let mut world = start(scripted().state(state));
    press(&mut world, Action::DockAsks);
    snap(&mut world, "asks-alerts-and-folds", dark);
}

fn asks_reopened(dark: bool) {
    let mut state = initial(dark, document_tile("m", "/repo/plan.md"), vec![]);
    if let Some(settings) = state.settings.as_mut() {
        settings.insert("uiScale".into(), "1.5".into());
    }
    state.asks = Some(vec![Ask {
        id: "a-text".into(),
        session_id: attn_protocol::SessionID::new("s1"),
        subject: "Release announcement".into(),
        base_dir: "/repo".into(),
        created_at: "2026-11-17T09:00:00Z".into(),
        parts: vec![
            AskPart {
                markdown: Some(
                    "The nightly export has finished. We can send the report after the follow-up check."
                        .into(),
                ),
                ..AskPart::default()
            },
            AskPart {
                question: Some(AskQuestion {
                    key: "q1".into(),
                    kind: attn_protocol::AskQuestionKind::Text,
                    prompt: "What should the release announcement say?".into(),
                    ..AskQuestion::default()
                }),
                ..AskPart::default()
            },
        ],
        ..Ask::default()
    }]);
    let mut world = World::start_sized(scripted().state(state), (1050.0, 780.0));
    world.open_desktop();
    press(&mut world, Action::DockAsks);
    world.gesture(|app| app.type_text("Response text."));
    world.gesture(|app| app.press("escape"));
    world.resize((800.0, 600.0));
    press(&mut world, Action::DockAsks);
    snap(&mut world, "asks-reopened", dark);
}

fn asks_empty(dark: bool) {
    let mut state = initial(dark, document_tile("m", "/repo/plan.md"), vec![]);
    state
        .settings
        .get_or_insert_with(Default::default)
        .insert("asks_enabled".into(), "true".into());
    let mut world = start(scripted().state(state));
    press(&mut world, Action::DockAsks);
    snap(&mut world, "asks-empty", dark);
}

fn asks_waiting(dark: bool, count: usize, name: &str) {
    let mut state = initial(dark, document_tile("m", "/repo/plan.md"), vec![]);
    state.asks = Some(
        (0..count)
            .map(|i| Ask {
                id: format!("a-{i}"),
                ..cache_ask("s1")
            })
            .collect(),
    );
    let mut world = start(scripted().state(state));
    snap(&mut world, name, dark);
}

fn asks_choices(dark: bool) {
    let mut state = initial(dark, document_tile("m", "/repo/plan.md"), vec![]);
    state.asks = Some(vec![cache_ask("s1")]);
    let mut world = start(scripted().state(state));
    press(&mut world, Action::DockAsks);
    snap(&mut world, "asks-choices", dark);
}

fn asks_sections(dark: bool, stacked: bool) {
    let mut state = initial(dark, document_tile("m", "/repo/plan.md"), vec![]);
    let sessions = state.sessions.get_or_insert_default();
    sessions[1].turn_owed = Some(true);
    sessions[1].turn_opened_at = Some(minutes_ago(12));
    sessions.push(Session {
        turn_owed: Some(true),
        turn_opened_at: Some(minutes_ago(30)),
        turn_snoozed_until: Some(minutes_ago(-90)),
        ..session("nap", "idle")
    });
    let ask = |id: &str, session: &str, subject: &str| Ask {
        id: id.into(),
        session_id: attn_protocol::SessionID::new(session),
        subject: subject.into(),
        ..cache_ask(session)
    };
    state.asks = Some(vec![
        ask("a-cache", "s1", "Cache store"),
        ask("a-nap", "nap", "Ship on that date?"),
        Ask {
            reply: Some(attn_protocol::AskReply {
                answered_at: minutes_ago(40),
                ..attn_protocol::AskReply::default()
            }),
            ..ask("a-done", "s4", "Rename the export")
        },
    ]);
    let mut world = if stacked {
        let mut world = World::start_sized(scripted().state(state), (640.0, 720.0));
        world.open_desktop();
        world
    } else {
        start(scripted().state(state))
    };
    press(&mut world, Action::DockAsks);
    click(&mut world, Target::key("asks.replied"));
    let name = if stacked {
        "asks-sections-stacked"
    } else {
        "asks-sections"
    };
    snap(&mut world, name, dark);
}

fn asks_grouped(dark: bool, stacked: bool) {
    let mut state = initial(dark, document_tile("m", "/repo/plan.md"), vec![]);
    let sessions = state.sessions.get_or_insert_default();
    sessions[1].turn_owed = Some(true);
    sessions[1].turn_opened_at = Some(minutes_ago(12));
    sessions[1].label = "api-refactor".into();
    sessions[2].label = "web-checkout".into();
    sessions.push(Session {
        label: "release-bot".into(),
        turn_owed: Some(true),
        turn_opened_at: Some(minutes_ago(30)),
        turn_snoozed_until: Some(minutes_ago(-90)),
        ..session("nap", "idle")
    });
    let ask = |id: &str, session: &str, subject: &str, ago_mins: i64| Ask {
        id: id.into(),
        session_id: attn_protocol::SessionID::new(session),
        subject: subject.into(),
        created_at: minutes_ago(ago_mins),
        ..cache_ask(session)
    };
    state.asks = Some(vec![
        ask("a-cache", "s1", "Cache store", 12),
        ask("a-migrate", "s1", "Drop legacy session index?", 4),
        ask("a-banner", "s2", "Release banner copy", 8),
        ask("a-nap", "nap", "Ship on that date?", 30),
        Ask {
            reply: Some(attn_protocol::AskReply {
                answered_at: minutes_ago(40),
                ..attn_protocol::AskReply::default()
            }),
            ..ask("a-done", "s4", "Rename the export", 50)
        },
    ]);
    let mut world = if stacked {
        let mut world = World::start_sized(scripted().state(state), (640.0, 720.0));
        world.open_desktop();
        world
    } else {
        start(scripted().state(state))
    };
    press(&mut world, Action::DockAsks);
    click(&mut world, Target::key("asks.replied"));
    let name = if stacked {
        "asks-grouped-stacked"
    } else {
        "asks-grouped"
    };
    snap(&mut world, name, dark);
}

fn cache_ask(session: &str) -> Ask {
    let choice = |label: &str, description: &str| AskChoice {
        label: label.into(),
        description: Some(description.into()),
    };
    Ask {
        id: "a-cache".into(),
        session_id: attn_protocol::SessionID::new(session),
        subject: "Cache store".into(),
        base_dir: "/repo".into(),
        created_at: "2026-11-17T09:00:00Z".into(),
        parts: vec![
            AskPart {
                markdown: Some(
                    "Deploys empty the cache, so the first requests after one are slow.".into(),
                ),
                ..AskPart::default()
            },
            AskPart {
                question: Some(AskQuestion {
                    key: "store".into(),
                    kind: attn_protocol::AskQuestionKind::One,
                    prompt: "Which store should keep the cache?".into(),
                    context: Some(
                        "Postgres runs already; Redis is faster but adds a service to operate."
                            .into(),
                    ),
                    choices: vec![
                        choice("Postgres", "already deployed"),
                        choice("Redis", "faster, one more service"),
                    ],
                    recommended: Some("Postgres".into()),
                    ..AskQuestion::default()
                }),
                ..AskPart::default()
            },
        ],
        ..Ask::default()
    }
}

fn asks_preview(dark: bool) {
    let mut state = tended_agent(dark);
    state.asks = Some(vec![
        cache_ask("s0"),
        Ask {
            id: "a-name".into(),
            session_id: attn_protocol::SessionID::new("s0"),
            subject: "Release name".into(),
            base_dir: "/repo".into(),
            created_at: "2026-11-17T09:05:00Z".into(),
            parts: vec![AskPart {
                question: Some(AskQuestion {
                    key: "name".into(),
                    kind: attn_protocol::AskQuestionKind::Text,
                    prompt: "What should the release be called?".into(),
                    ..AskQuestion::default()
                }),
                ..AskPart::default()
            }],
            ..Ask::default()
        },
    ]);
    let mut world = start(scripted().state(state));
    world.gesture(|app| {
        let chip = app
            .runtime
            .find("tile.a.ask")
            .expect("the ask chip is laid out");
        app.move_to(chip);
    });
    world.advance(std::time::Duration::from_secs(1));
    snap(&mut world, "asks-preview", dark);
}

#[derive(Clone, Copy, PartialEq)]
enum Clip {
    Loading,
    Unplayable,
    Off,
    Plays,
}

const RECORDING: &str = "/repo/routines-seven-scenes.mp4";

fn video_module() -> ModuleSourceEvent {
    ModuleSourceEvent {
        module: "video".into(),
        title: "Video".into(),
        profile_id: ProfileID::new("work"),
        built_in: Some(true),
        files: BTreeMap::from([(
            "player.luau".to_owned(),
            include_str!("../../../../internal/modules/builtin/video/player.luau").to_owned(),
        )]),
        screens: vec![ModuleScreen {
            name: "player".into(),
            place: attn_protocol::ModulePlace::Tile,
            script: Some("player.luau".into()),
            opens: Some(vec!["mp4".into(), "mov".into(), "m4v".into()]),
            ..ModuleScreen::default()
        }],
        ..ModuleSourceEvent::new()
    }
}

fn video_world(dark: bool, clip: Clip, in_ask: bool) -> World {
    let tile = if in_ask {
        document_tile("m", "/repo/plan.md")
    } else {
        json!({
            "type": "tile", "tile_id": "m", "tile_kind": "module",
            "tile_params": json!({"module": "video", "screen": "player", "subject": {"attn": "file", "machine": attn_testkit::HOME_MACHINE_ID, "path": RECORDING}}).to_string(),
        })
    };
    let mut state = initial(dark, tile, Vec::new());
    state.desktops.as_mut().expect("desktops")[0].active_pane_id = "m".into();
    if clip != Clip::Off {
        (state.settings.as_mut().expect("settings")).insert(
            "file_openers.effective".into(),
            json!({"mp4": {"opener": "video/player"}}).to_string(),
        );
    }
    if in_ask {
        state.asks = Some(vec![Ask {
            id: "a-video".into(),
            session_id: attn_protocol::SessionID::new("s0"),
            subject: "Is a used-up routine gone soon enough?".into(),
            base_dir: "/repo".into(),
            created_at: "2026-11-17T09:00:00Z".into(),
            parts: vec![
                AskPart {
                    markdown: Some("Scene 6 of [routines-seven-scenes.mp4](routines-seven-scenes.mp4#t=12): the one-time routine did its work and left the list.".into()),
                    ..AskPart::default()
                },
                AskPart {
                    question: Some(AskQuestion {
                        key: "q1".into(),
                        kind: attn_protocol::AskQuestionKind::Text,
                        prompt: "Should the list keep it for a day?".into(),
                        ..AskQuestion::default()
                    }),
                    ..AskPart::default()
                },
            ],
            ..Ask::default()
        }]);
    }
    let daemon = scripted().state(state);
    match clip {
        Clip::Loading => daemon.on("file_open", |_| Vec::<Value>::new()),
        Clip::Unplayable => daemon.on_file_open(|_| Ok(b"not a video".to_vec())),
        _ => daemon
            .on_file_open(|_| Ok(include_bytes!("../tests/fixtures/twenty-seconds.mp4").to_vec())),
    };
    let mut world = start(daemon);
    world.daemon.emit(video_module());
    world.settle();
    if in_ask {
        press(&mut world, Action::DockAsks);
        world.gesture(|app| app.click(Target::role("link").name("routines-seven-scenes.mp4")));
        world.settle();
    }
    world
}

fn video_player(dark: bool) {
    for (clip, name) in [
        (Clip::Loading, "loading"),
        (Clip::Unplayable, "failed"),
        (Clip::Off, "off"),
    ] {
        for (in_ask, place) in [(false, "tile"), (true, "panel")] {
            let name = format!("video-{place}-{name}");
            if drawing(&name) && (!in_ask || clip == Clip::Unplayable) {
                let mut world = video_world(dark, clip, in_ask);
                if clip == Clip::Unplayable {
                    world.settle_until("the recording turns out unplayable", |world| {
                        (world.screen()).find(Target::key("clip.failed")).is_some()
                    });
                }
                world.advance(std::time::Duration::from_secs(1));
                snap(&mut world, &name, dark);
            }
        }
    }
    if cfg!(target_os = "macos") {
        video_plays(dark);
    }
}

fn video_plays(dark: bool) {
    for (in_ask, place) in [(false, "tile"), (true, "panel")] {
        if !drawing(&format!("video-{place}-paused")) {
            continue;
        }
        let mut world = video_world(dark, Clip::Plays, in_ask);
        world.settle_until("the recording has its length", |world| {
            (world.screen().find(Target::key("time")))
                .and_then(|time| time.name)
                .is_some_and(|said| said.ends_with("/ 0:20"))
        });
        if !in_ask {
            world.gesture(|app| app.click(Target::key("play")));
        }
        world.gesture(|app| app.move_to((2.0, 2.0)));
        world.advance(std::time::Duration::from_secs(1));
        snap(&mut world, &format!("video-{place}-away"), dark);
        let clip = world.screen().get(Target::key("clip")).key.unwrap();
        let [x, y, w, h] = world.rect(&clip);
        let middle = ((x + w / 2.0) as f32, (y + h / 2.0) as f32);
        world.gesture(|app| app.move_to(middle));
        world.settle();
        snap(&mut world, &format!("video-{place}-pointer"), dark);
        for (key, name) in [("space", "paused"), (".", "step"), ("f", "full")] {
            world.gesture(|app| app.press(key));
            world.advance(std::time::Duration::from_millis(100));
            snap(&mut world, &format!("video-{place}-{name}"), dark);
        }
    }
}

fn asks_panel_tabs(dark: bool, many: bool) {
    let mut state = initial(
        dark,
        document_tile("m", "/repo/plan.md"),
        vec![seed("s-shop", "Ship the shop checks", "growing", None)],
    );
    let mut files = vec!["release-notes.md", "plan.md"];
    if many {
        files.extend([
            "north-wing.md",
            "south-wing.md",
            "cellar.md",
            "attic.md",
            "garage.md",
        ]);
    }
    let links: Vec<String> = files.iter().map(|f| format!("[{f}]({f})")).collect();
    state.asks = Some(vec![Ask {
        id: "a-shop".into(),
        session_id: attn_protocol::SessionID::new("s0"),
        subject: "Ship the shop".into(),
        base_dir: "/repo".into(),
        seed_id: Some("s-shop".into()),
        created_at: "2026-11-17T09:00:00Z".into(),
        parts: vec![
            AskPart {
                markdown: Some(format!("Read {} before you choose.", links.join(", "))),
                ..AskPart::default()
            },
            AskPart {
                question: Some(AskQuestion {
                    key: "q1".into(),
                    kind: attn_protocol::AskQuestionKind::Text,
                    prompt: "Ship it today?".into(),
                    ..AskQuestion::default()
                }),
                ..AskPart::default()
            },
        ],
        references: Some(
            files
                .iter()
                .map(|f| AskReference {
                    kind: attn_protocol::AskReferenceKind::File,
                    text: (*f).into(),
                    host: None,
                    path: format!("/repo/{f}"),
                    line: 1,
                })
                .collect(),
        ),
        ..Ask::default()
    }]);
    state.sessions.get_or_insert_default().push(Session {
        id: attn_protocol::SessionID::new("shell-shop"),
        label: "shell-shop".into(),
        agent: "shell".into(),
        state: attn_protocol::SessionState::Idle,
        directory: SHOP.into(),
        profile_id: ProfileID::new(PROFILE),
        ..Session::default()
    });
    state.terminal_bindings = Some(vec![TerminalBinding {
        ask_id: Some("a-shop".into()),
        move_check: None,
        chat_sign_in: None,
        session_id: attn_protocol::SessionID::new("shell-shop"),
        terminal_id: attn_protocol::TerminalID::new("rt-shop"),
    }]);
    let mut world = start(scripted().state(state));
    press(&mut world, Action::DockAsks);
    let mut frame = vec![0x01, b"rt-shop".len() as u8];
    frame.extend_from_slice(b"rt-shop");
    frame.extend_from_slice(&1u32.to_be_bytes());
    frame.extend_from_slice(
        b"\x1b]133;A\x07$ \x1b]133;B\x07make check\r\n\x1b]133;C\x07running\r\n",
    );
    world.daemon.emit_frame(frame);
    world.settle();
    click(&mut world, Target::key("asks.open-seed"));
    for f in &files {
        world.gesture(|app| app.click(Target::key(*f)));
    }
    let (step, times) = if many {
        ("mod+shift+[", 4)
    } else {
        ("mod+shift+]", 1)
    };
    for _ in 0..times {
        world.gesture(|app| app.press(step));
    }
    snap(
        &mut world,
        if many {
            "asks-panel-tabs-folded"
        } else {
            "asks-panel-tabs"
        },
        dark,
    );
}

fn asks_panel_column(dark: bool) {
    let mut state = initial(
        dark,
        document_tile("m", "/repo/plan.md"),
        vec![seed("s-shop", "Ship the shop checks", "growing", None)],
    );
    state.outposts = Some(vec![OutpostInfo {
        id: "outpost-ai".into(),
        name: "ai-sandbox".into(),
        destination: "ai-sandbox:2200".into(),
        state: attn_protocol::OutpostState::Connected,
        reach: attn_protocol::OutpostReach::Reachable,
        state_since: "2026-11-13T08:00:00Z".into(),
        ..OutpostInfo::default()
    }]);
    state.asks = Some(vec![Ask {
        id: "a-shop".into(),
        session_id: attn_protocol::SessionID::new("s0"),
        subject: "Ship the shop".into(),
        base_dir: "/repo".into(),
        seed_id: Some("s-shop".into()),
        created_at: "2026-11-17T09:00:00Z".into(),
        parts: vec![
            AskPart {
                markdown: Some("Read [plan.md](plan.md) before you choose.".into()),
                ..AskPart::default()
            },
            AskPart {
                question: Some(AskQuestion {
                    key: "q1".into(),
                    kind: attn_protocol::AskQuestionKind::Text,
                    prompt: "Ship it today?".into(),
                    ..AskQuestion::default()
                }),
                ..AskPart::default()
            },
        ],
        references: Some(vec![AskReference {
            kind: attn_protocol::AskReferenceKind::File,
            text: "plan.md".into(),
            host: None,
            path: "/repo/plan.md".into(),
            line: 1,
        }]),
        ..Ask::default()
    }]);
    let sessions = state.sessions.get_or_insert_default();
    sessions.push(Session {
        id: attn_protocol::SessionID::new("shell-shop"),
        label: "shell-shop".into(),
        agent: "shell".into(),
        state: attn_protocol::SessionState::Idle,
        directory: SHOP.into(),
        profile_id: ProfileID::new(PROFILE),
        ..Session::default()
    });
    sessions.push(Session {
        id: attn_protocol::SessionID::new("shell-sandbox"),
        label: "shell-sandbox".into(),
        agent: "shell".into(),
        state: attn_protocol::SessionState::Idle,
        host: Some("outpost-ai".into()),
        directory: "/home/me/projects/attn--asks-panel-column-with-a-long-folder".into(),
        profile_id: ProfileID::new(PROFILE),
        ..Session::default()
    });
    state.terminal_bindings = Some(vec![
        TerminalBinding {
            ask_id: Some("a-shop".into()),
            move_check: None,
            chat_sign_in: None,
            session_id: attn_protocol::SessionID::new("shell-shop"),
            terminal_id: attn_protocol::TerminalID::new("rt-shop"),
        },
        TerminalBinding {
            ask_id: Some("a-shop".into()),
            move_check: None,
            chat_sign_in: None,
            session_id: attn_protocol::SessionID::new("shell-sandbox"),
            terminal_id: attn_protocol::TerminalID::new("rt-sandbox"),
        },
    ]);
    let daemon = scripted().state(state);
    daemon.on("tile_document_read", |r: &Request| {
        json!({"event": "tile_document_read_result", "request_id": r["request_id"], "success": true,
            "path": r["path"],
            "content": "# The shop plan\n\nShip the checkout before the cart rework.\n\n## Steps\n\n1. Run `make check` on the shop.\n2. Read the install guide on ai-sandbox.\n3. Answer the ask.\n\n| Part | State |\n|---|---|\n| cart | green |\n| checkout | green |\n"})
    });
    let mut world = start(daemon);
    press(&mut world, Action::DockAsks);
    let mut frame = vec![0x01, b"rt-shop".len() as u8];
    frame.extend_from_slice(b"rt-shop");
    frame.extend_from_slice(&1u32.to_be_bytes());
    frame.extend_from_slice(
        b"\x1b]133;A\x07$ \x1b]133;B\x07make check\r\n\x1b]133;C\x07go test ./...\r\nok   shop/cart     0.412s\r\nok   shop/checkout 1.087s\r\n",
    );
    world.daemon.emit_frame(frame);
    world.settle();
    click(&mut world, Target::key("asks.open-seed"));
    snap(&mut world, "asks-panel-column-seed", dark);
    world.gesture(|app| app.click(Target::key("plan.md")));
    snap(&mut world, "asks-panel-column-file", dark);
    world.gesture(|app| app.press("mod+shift+]"));
    snap(&mut world, "asks-panel-column", dark);
}

fn notebook(dark: bool) {
    let mut world = with_document(dark);
    world
        .automate("run", json!({ "name": "notebook.openFullscreen" }))
        .unwrap();
    world.settle();
    snap(&mut world, "notebook", dark);
}

fn notebook_tree(dark: bool) {
    let mut state = initial(dark, document_tile("m", "/repo/plan.md"), vec![]);
    if let Some(settings) = state.settings.as_mut() {
        settings.insert(
            "notebook.root.effective".to_owned(),
            "/home/me/notebook".to_owned(),
        );
    }
    let daemon = scripted().state(state);
    daemon.on("fs_list", |req| {
        let entry = |path: &str, is_dir: bool| {
            let name = path.rsplit('/').next().unwrap_or(path);
            json!({ "path": path, "name": name, "is_dir": is_dir, "size": 1 })
        };
        let entries = match req["path"].as_str().unwrap_or("") {
            "" => vec![
                entry("journal", true),
                entry("knowledge", true),
                entry("todo.md", false),
            ],
            "knowledge" => vec![entry("knowledge/index.md", false)],
            _ => vec![],
        };
        json!({ "event": "fs_list_result", "success": true, "entries": entries })
    });
    let mut world = start(daemon);
    deliver(&mut world, "/repo/plan.md", DOCUMENT, None);
    world
        .automate("run", json!({ "name": "notebook.openFullscreen" }))
        .unwrap();
    world.settle();
    unfold_tree(&mut world, "notebook");
    click(&mut world, Target::key("notebook.file.knowledge"));
    snap(&mut world, "notebook-tree", dark);
}

fn review_file(dark: bool) {
    let mut world = review_alone(dark);
    tap(&mut world, Key::Right);
    tap(&mut world, Key::Enter);
    snap(&mut world, "review-file", dark);
}

fn review_keys(dark: bool) {
    let mut world = review_alone(dark);
    world.gesture(|app| app.type_text("?"));
    snap(&mut world, "review-keys", dark);
}

fn review_alone(dark: bool) -> World {
    review_alone_with(dark, review())
}

fn review_alone_with(dark: bool, bundle: ReviewBundle) -> World {
    let mut world = review_beside_agent_with(dark, bundle);
    click(&mut world, Target::key("tile.m.focus"));
    focus_review(&mut world);
    world
}

fn review_server_missing(dark: bool) {
    let mut bundle = review();
    bundle.navigation = vec![attn_protocol::ReviewNavigation {
        language: "go".into(),
        file: "main.go".into(),
        state: "missing".into(),
        ..Default::default()
    }];
    let mut world = review_alone_with(dark, bundle);
    snap(&mut world, "review-server-missing", dark);
}

fn review_beside_agent(dark: bool) -> World {
    review_beside_agent_with(dark, review())
}

fn review_beside_agent_with(dark: bool, bundle: ReviewBundle) -> World {
    let mut bound = document_tile("m", "/repo/review.md");
    bound["tile_session_id"] = json!("s0");
    let tiles = row(vec![bound, document_tile("n", "/repo/notes.md")]);
    let mut state = initial(dark, tiles, vec![]);
    if let Some(desktop) = state.desktops.as_mut().and_then(|d| d.first_mut()) {
        desktop.active_pane_id = "m".into();
    }
    let daemon = scripted().state(state);
    serve_totals(&daemon);
    let mut world = start(daemon);
    deliver(&mut world, "/repo/review.md", REVIEW, Some(bundle));
    deliver_to(&mut world, "n", "/repo/notes.md", "# Notes\n", None);
    world
}

fn review_popped_narrow(dark: bool) {
    let fence = REVIEW.lines().count() as i64 + 2;
    let document = format!(
        "{REVIEW}\n```mermaid\nsequenceDiagram\n  participant poll as Poll\n  participant totals as Totals\n  poll->>totals: Sum(rows)\n```\n"
    );
    let mut bundle = review();
    let stop = bundle.stops[0].heading_line;
    bundle.flows = vec![ReviewFlow {
        line: fence,
        drawn: true,
        participants: ["poll", "totals"]
            .map(|id| ReviewFlowParticipant {
                id: id.into(),
                label: id.into(),
                actor: false,
            })
            .to_vec(),
        messages: vec![ReviewFlowMessage {
            line: fence + 4,
            from: "poll".into(),
            to: "totals".into(),
            arrow: "->>".into(),
            text: "Sum(rows)".into(),
            stop_line: Some(stop),
            ..ReviewFlowMessage::default()
        }],
        ..ReviewFlow::default()
    }];
    let mut tile = document_tile("m", "/repo/review.md");
    tile["window"] = json!({"x": 10.0, "y": 20.0, "width": 400.0, "height": 760.0});
    let daemon = scripted().state(initial(dark, row(vec![pane("a"), tile]), vec![]));
    serve_totals(&daemon);
    let mut world = start(daemon);
    deliver(&mut world, "/repo/review.md", &document, Some(bundle));
    snap_tile_window(&mut world, "review-popped-narrow", dark);
}

fn review_beside(dark: bool) {
    let mut world = review_beside_agent(dark);
    focus_review(&mut world);
    snap(&mut world, "review-beside", dark);
}

fn review_focused(dark: bool) {
    let mut world = review_alone(dark);
    snap(&mut world, "review-focused", dark);
}

fn review_walkthrough(dark: bool) {
    let mut world = review_alone(dark);
    world.gesture(|app| app.type_text("2"));
    snap(&mut world, "review-walkthrough", dark);
}

fn review_search(dark: bool) {
    let mut world = review_alone(dark);
    world.gesture(|app| app.type_text("/"));
    snap(&mut world, "review-search", dark);
}

fn review_send_sheet(dark: bool) {
    let mut world = review_alone(dark);
    press(&mut world, Action::MarkdownSendAnnotations);
    snap(&mut world, "review-send-sheet", dark);
}

/// A path two folders deep under a worktree whose basename is long, in Latin and in CJK.
const LONG_PATH: &str =
    "crates/build-and-release-platform-本番の権限を移行する作業ツリー/src/totals.rs";

fn review_search_for(dark: bool, query: &str, answer: Value) -> World {
    let mut world = review_alone(dark);
    world
        .daemon
        .on("review_search", move |_: &Request| answer.clone());
    world.gesture(|app| app.type_text("/"));
    world.gesture(|app| app.type_text(query));
    world.settle();
    world
}

fn review_search_found(dark: bool) {
    let mut world = review_search_for(
        dark,
        "sum",
        json!({"event": "review_search_result", "success": true,
            "files": ["totals.rs", LONG_PATH],
            "hits": [
                {"path": "totals.rs", "line": 3, "text": "    let total = sum_to(10);"},
                {"path": "totals.rs", "line": 7, "text": "fn sum_to(limit: u32) -> u32 {"},
                {"path": LONG_PATH, "line": 128, "text": "    // 合計は sum_to が上限まで数えて返す。上限は呼び出し側が名前で渡すので、範囲を二か所で書かずに済む。"},
                {"path": "README.md", "line": 12, "text": "`sum_to(3)` returns 6."}
            ],
            "problem": "over 200 lines match; the first 200 are shown. Search for something more specific."}),
    );
    snap(&mut world, "review-search-found", dark);
}

fn review_search_nothing(dark: bool) {
    let mut world = review_search_for(
        dark,
        "subtotal",
        json!({"event": "review_search_result", "success": true, "files": [], "hits": []}),
    );
    snap(&mut world, "review-search-nothing", dark);
}

fn review_search_failed(dark: bool) {
    let mut world = review_search_for(
        dark,
        "sum",
        json!({"event": "review_search_result", "success": false,
            "error": "git grep could not read the repository"}),
    );
    snap(&mut world, "review-search-failed", dark);
}

fn review_on_sum_to<R: attn_testkit::IntoReplies>(
    dark: bool,
    answer: impl Fn(&Request) -> R + Send + 'static,
) -> World {
    let mut world = review_alone(dark);
    world.daemon.on("code_nav", answer);
    tap(&mut world, Key::Right);
    for _ in 0..4 {
        tap(&mut world, Key::Down);
    }
    world
}

fn nav_place(path: &str, line: i64, text: &str) -> Value {
    json!({"path": path, "outside": path.starts_with('/'), "line": line, "character": 4,
        "end_line": line, "end_character": 10, "text": text})
}

fn review_nav_uses(dark: bool) {
    let mut world = review_on_sum_to(dark, |_: &Request| {
        let mut places = vec![
            nav_place("totals.rs", 3, "    let total = sum_to(10);"),
            nav_place(LONG_PATH, 128, "    let 合計 = sum_to(上限);"),
            nav_place(
                "/usr/lib/rustlib/src/rust/library/core/src/iter/traits/accum.rs",
                149,
                "        fn sum<I: Iterator<Item = Self>>(iter: I) -> Self {",
            ),
        ];
        places.extend((0..30).map(|i| {
            nav_place(
                &format!("benches/sum_{i}.rs"),
                i + 10,
                "    b.iter(|| sum_to(black_box(1_000)));",
            )
        }));
        json!({"event": "code_nav_result", "success": true, "language": "rust", "locations": places})
    });
    world.gesture(|app| app.type_text("gr"));
    world.gesture(|app| app.type_text("d"));
    snap(&mut world, "review-nav-uses", dark);
}

fn review_nav_type(dark: bool) {
    let mut world = review_on_sum_to(dark, |_: &Request| {
        json!({"event": "code_nav_result", "success": true, "language": "rust",
            "text": "pub fn sum_to(limit: u32) -> u32\n\nSums the numbers from one to `limit`, both ends included. Returns 0 when `limit` is 0."})
    });
    world.gesture(|app| app.type_text("K"));
    world.gesture(|app| app.type_text("d"));
    snap(&mut world, "review-nav-type", dark);
}

fn review_nav_picking(dark: bool) {
    let mut world = review_on_sum_to(dark, |_: &Request| json!({}));
    world.gesture(|app| app.type_text("gd"));
    snap(&mut world, "review-nav-picking", dark);
}

fn review_nav_failed(dark: bool) {
    let mut world = review_on_sum_to(dark, |_: &Request| {
        json!({"event": "code_nav_result", "success": false,
            "error": "rust-analyzer stopped before it answered"})
    });
    world.gesture(|app| app.type_text("gd"));
    world.gesture(|app| app.type_text("d"));
    snap(&mut world, "review-nav-failed", dark);
}

fn review_nav_offer(dark: bool) {
    let mut world = review_on_sum_to(dark, |_: &Request| ());
    world.gesture(|app| app.type_text("gd"));
    world.gesture(|app| app.type_text("d"));
    tap(&mut world, Key::Up);
    world.advance(std::time::Duration::from_secs(2));
    let asked = world.daemon.sent_of("code_nav")[0].clone();
    world.daemon.reply_to(
        &asked,
        json!({"event": "code_nav_result", "success": true, "language": "rust",
            "locations": [nav_place("totals.rs", 7, "fn sum_to(limit: u32) -> u32 {")]}),
    );
    world.settle();
    snap(&mut world, "review-nav-offer", dark);
}

fn review_editing(dark: bool, answer: Value) -> World {
    let mut world = review_alone(dark);
    world
        .daemon
        .on("review_edit", move |_: &Request| answer.clone());
    tap(&mut world, Key::Right);
    tap(&mut world, Key::Enter);
    for _ in 0..4 {
        tap(&mut world, Key::Down);
    }
    world.gesture(|app| app.type_text("i"));
    world
}

fn review_edit(dark: bool) {
    let mut world = review_editing(dark, json!({}));
    snap(&mut world, "review-edit", dark);
}

fn review_edit_refused(dark: bool) {
    let mut world = review_editing(
        dark,
        json!({"event": "review_edit_result", "success": false,
            "error": "cannot write totals.rs: permission denied"}),
    );
    world.gesture(|app| app.type_text(" // named"));
    tap(&mut world, Key::Enter);
    snap(&mut world, "review-edit-refused", dark);
}

/// The review's document with a sequence diagram of every part the diagram draws: a person,
/// a name on two lines, a block with a section, a caption, a call to itself, a dashed answer
/// and a lost one, and a label long enough to wrap.
const REVIEW_MAP: &str = "
```mermaid after
sequenceDiagram
  actor you as Reader
  participant main as main<br/>totals.rs
  participant sum as sum_to
  you->>main: cargo run
  alt limit given
  main->>sum: sum_to(10)
  sum->>sum: (1..=limit).sum() over every number from one up to the limit
  else no limit
  main-xsum: sum_to()
  end
  sum-->>main: 55
```
";

fn review_map_document() -> String {
    format!("{REVIEW}{REVIEW_MAP}")
}

fn review_map_line(text: &str) -> i64 {
    review_map_document()
        .lines()
        .position(|l| l.contains(text))
        .expect("a line of the map's document") as i64
        + 1
}

fn review_map_bundle() -> ReviewBundle {
    let line = review_map_line;
    let participant = |id: &str, label: &str, actor: bool| ReviewFlowParticipant {
        id: id.into(),
        label: label.into(),
        actor,
    };
    let message = |at: &str, from: &str, to: &str, arrow: &str, text: &str, stop: Option<i64>| {
        ReviewFlowMessage {
            line: line(at),
            from: from.into(),
            to: to.into(),
            arrow: arrow.into(),
            text: text.into(),
            stop_line: stop,
            ..ReviewFlowMessage::default()
        }
    };
    ReviewBundle {
        frame: "map".into(),
        flows: vec![ReviewFlow {
            line: line("```mermaid after"),
            side: Some("after".into()),
            drawn: true,
            participants: vec![
                participant("you", "Reader", true),
                participant("main", "main<br/>totals.rs", false),
                participant("sum", "sum_to", false),
            ],
            note: Some("main names the limit once; sum_to owns the range.".into()),
            messages: vec![
                message("you->>main", "you", "main", "->>", "cargo run", None),
                ReviewFlowMessage {
                    note: Some(
                        "the inline range moved into the helper, which names its limit".into(),
                    ),
                    ..message("main->>sum", "main", "sum", "->>", "sum_to(10)", Some(20))
                },
                message(
                    "sum->>sum",
                    "sum",
                    "sum",
                    "->>",
                    "(1..=limit).sum() over every number from one up to the limit",
                    Some(26),
                ),
                message("main-xsum", "main", "sum", "-x", "sum_to()", None),
                message("sum-->>main", "sum", "main", "-->>", "55", None),
            ],
            groups: vec![
                ReviewFlowGroup {
                    line: line("alt limit given"),
                    kind: "alt".into(),
                    label: "limit given".into(),
                    first_message: line("main->>sum"),
                    last_message: line("main-xsum"),
                    ..ReviewFlowGroup::default()
                },
                ReviewFlowGroup {
                    line: line("else no limit"),
                    kind: "else".into(),
                    label: "no limit".into(),
                    first_message: line("main-xsum"),
                    last_message: line("main-xsum"),
                    block: Some(line("alt limit given")),
                },
            ],
        }],
        ..review()
    }
}

fn review_diagram(dark: bool) {
    let mut world = review_beside_agent(dark);
    deliver(
        &mut world,
        "/repo/review.md",
        &review_map_document(),
        Some(review_map_bundle()),
    );
    world.gesture(|app| app.click(Target::key("tile.m.focus")));
    focus_review(&mut world);
    tap(&mut world, Key::Right);
    snap(&mut world, "review-diagram", dark);
}

fn review_composer(dark: bool) {
    let mut world = review_alone(dark);
    write_review_note(&mut world);
    snap(&mut world, "review-composer", dark);
}

fn review_composer_beside(dark: bool) {
    let mut world = review_beside_agent(dark);
    focus_review(&mut world);
    write_review_note(&mut world);
    snap(&mut world, "review-composer-beside", dark);
}

fn write_review_note(world: &mut World) {
    tap(world, Key::Down);
    world.gesture(|app| app.type_text("c"));
    world.gesture(|app| app.type_text("Name the case this misses."));
}

fn review_send_beside(dark: bool) {
    let mut world = review_beside_agent(dark);
    focus_review(&mut world);
    press(&mut world, Action::MarkdownSendAnnotations);
    snap(&mut world, "review-send-beside", dark);
}

fn launcher_empty_desktop(dark: bool) {
    let mut world = start(launcher_daemon(dark, true));
    snap(&mut world, "launcher-empty-desktop", dark);
}

fn automation_form(dark: bool) -> World {
    let daemon = scripted().state(initial(dark, document_tile("m", "/repo/plan.md"), vec![]));
    daemon
        .on("automation_definitions_get", |_: &Request| {
            message(AutomationDefinitionsResultMessage {
                success: true,
                definitions: Some(Vec::new()),
                ..AutomationDefinitionsResultMessage::new()
            })
        })
        .on("automation_schedule_preview", |_: &Request| {
            message(AutomationSchedulePreviewResultMessage {
                success: true,
                times: Some(vec!["2030-06-03T09:00:00Z".into()]),
                ..AutomationSchedulePreviewResultMessage::new()
            })
        });
    let mut world = start(daemon);
    for key in [
        "titlebar.automations",
        "automations.new",
        "automations.form.trigger-scheduled",
    ] {
        click(&mut world, Target::key(key));
    }
    world
}

fn automation_new(dark: bool) {
    let mut world = automation_form(dark);
    snap(&mut world, "automation-new", dark);
}

fn automation_hour(dark: bool) {
    let mut world = automation_form(dark);
    click(
        &mut world,
        Target::key("automations.form.schedule-days-hour-trigger"),
    );
    world.gesture(|app| app.press("escape"));
    world.gesture(|app| app.press("down"));
    world.gesture(|app| app.press("up"));
    snap(&mut world, "automation-hour", dark);
}

fn automation_time_zones(dark: bool) {
    let mut world = automation_form(dark);
    click(&mut world, Target::key("automations.form.time-zone"));
    world.gesture(|app| {
        app.press("mod+a");
        app.type_text("america/n");
        app.press("down");
    });
    snap(&mut world, "automation-time-zones", dark);
}

fn automations_daemon(dark: bool, definitions: Vec<AutomationDefinitionSummary>) -> Daemon {
    let daemon = scripted().state(initial(dark, document_tile("m", "/repo/plan.md"), vec![]));
    daemon
        .on("automation_definitions_get", move |_: &Request| {
            message(AutomationDefinitionsResultMessage {
                success: true,
                definitions: Some(definitions.clone()),
                ..AutomationDefinitionsResultMessage::new()
            })
        })
        .on("automation_runs_get", |r: &Request| {
            let run = |id: &str, state: &str, created: &str, delivered: Option<&str>| {
                AutomationRunSummary {
                    id: id.into(),
                    definition_id: 2,
                    state: state.into(),
                    created_at: created.into(),
                    updated_at: created.into(),
                    delivered_at: delivered.map(Into::into),
                    occurrence_key: Some(format!("scheduled:{created}")),
                    session_id: Some(attn_protocol::SessionID::new("s0")),
                    last_error: (state == "failed")
                        .then(|| "the agent exited before it answered".into()),
                    ..AutomationRunSummary::default()
                }
            };
            message(AutomationRunsResultMessage {
                success: true,
                definition_id: r["definition_id"].as_i64().unwrap_or_default(),
                runs: Some(vec![
                    run(
                        "r1",
                        "delivered",
                        "2030-06-03T07:00:00Z",
                        Some("2030-06-03T07:00:04Z"),
                    ),
                    run("r2", "failed", "2030-06-02T07:00:00Z", None),
                ]),
                ..AutomationRunsResultMessage::new()
            })
        })
        .on("automation_definition_get", |_: &Request| {
            message(AutomationDefinitionResultMessage {
                success: true,
                spec_json: Some(
                    json!({
                        "api_version": "attn.dev/automations/v1alpha1",
                        "id": 2,
                        "name": "Morning digest",
                        "trigger": {"type": "scheduled", "schedule": {"cron": "0 9 * * 1-5", "time_zone": "UTC"}, "continuity": "fresh", "catch_up": "latest"},
                        "prompt": "Summarise what changed overnight.",
                        "launch": {"driver": "codex", "model": "gpt-5.6-luna", "effort": "medium"},
                        "location": {"type": "directory", "path": "/repo"},
                    })
                    .to_string(),
                ),
                spec_yaml: Some(String::new()),
                definition: Some(scheduled_automation()),
                ..AutomationDefinitionResultMessage::new()
            })
        })
        .on("automation_schedule_preview", |_: &Request| {
            message(AutomationSchedulePreviewResultMessage {
                success: true,
                times: Some(vec![
                    "2030-06-03T09:00:00Z".into(),
                    "2030-06-04T09:00:00Z".into(),
                    "2030-06-05T09:00:00Z".into(),
                ]),
                ..AutomationSchedulePreviewResultMessage::new()
            })
        });
    daemon
}

fn scheduled_automation() -> AutomationDefinitionSummary {
    AutomationDefinitionSummary {
        id: 2,
        profile_id: ProfileID::new(PROFILE),
        name: "Morning digest".into(),
        enabled: true,
        revision: 1,
        trigger_type: "scheduled".into(),
        schedule_cron: Some("0 9 * * 1-5".into()),
        schedule_at: None,
        schedule_time_zone: Some("UTC".into()),
        launch_desktop: Some(LaunchDesktopSetting {
            label: Some("Morning digest (new)".into()),
            ..LaunchDesktopSetting::default()
        }),
        updated_at: "2030-06-01T07:00:00Z".into(),
        ..AutomationDefinitionSummary::default()
    }
}

fn automations() -> Vec<AutomationDefinitionSummary> {
    vec![
        AutomationDefinitionSummary {
            id: 1,
            profile_id: ProfileID::new(PROFILE),
            name: "Review the queue".into(),
            enabled: true,
            revision: 1,
            trigger_type: "manual".into(),
            launch_desktop: Some(LaunchDesktopSetting {
                label: Some("Review the queue (new)".into()),
                ..LaunchDesktopSetting::default()
            }),
            updated_at: "2030-06-01T07:00:00Z".into(),
            ..AutomationDefinitionSummary::default()
        },
        scheduled_automation(),
    ]
}

fn automations_open(dark: bool, definitions: Vec<AutomationDefinitionSummary>) -> World {
    let mut world = start(automations_daemon(dark, definitions));
    click(&mut world, Target::key("titlebar.automations"));
    world
}

fn automations_empty(dark: bool) {
    let mut world = automations_open(dark, Vec::new());
    snap(&mut world, "automations-empty", dark);
}

fn automations_listed(dark: bool) {
    let mut world = automations_open(dark, automations());
    snap(&mut world, "automations-listed", dark);
}

fn automations_selected(dark: bool) {
    let mut world = automations_open(dark, automations());
    click(&mut world, Target::key("automations.select.2"));
    snap(&mut world, "automations-selected", dark);
}

fn automation_edit(dark: bool) {
    let mut world = automations_open(dark, automations());
    click(&mut world, Target::key("automations.edit.2"));
    snap(&mut world, "automation-edit", dark);
}

fn automation_github(dark: bool) {
    let mut world = automations_open(dark, Vec::new());
    for key in ["automations.new", "automations.form.trigger-github"] {
        click(&mut world, Target::key(key));
    }
    snap(&mut world, "automation-github", dark);
}

fn automation_advanced(dark: bool) {
    let mut world = automations_open(dark, Vec::new());
    for key in ["automations.new", "automations.form.advanced"] {
        click(&mut world, Target::key(key));
    }
    snap(&mut world, "automation-advanced", dark);
}

fn troubled_automations() -> Vec<AutomationDefinitionSummary> {
    vec![
        AutomationDefinitionSummary {
            id: 1,
            profile_id: ProfileID::new(PROFILE),
            name: "Nightly dependency upgrade across every service repository".into(),
            enabled: true,
            revision: 1,
            trigger_type: "manual".into(),
            location_type: Some("repository_worktree".into()),
            updated_at: "2030-06-01T07:00:00Z".into(),
            ..AutomationDefinitionSummary::default()
        },
        AutomationDefinitionSummary {
            guard_check: Some(attn_protocol::AutomationGuardCheck {
                outcome: "failed".into(),
                checked_at: "2030-06-01T06:58:00Z".into(),
                checks_since_run: 3,
                detail: Some("git rev-parse HEAD: fatal: not a git repository (or any of the parent directories): .git".into()),
            }),
            last_run: Some(AutomationRunSummary {
                id: "r9".into(),
                definition_id: 2,
                state: "failed".into(),
                created_at: "2030-06-01T07:00:00Z".into(),
                updated_at: "2030-06-01T07:00:00Z".into(),
                last_error: Some("Codex does not trust /home/someone/projects/InternationalEngineeringObservability".into()),
                fix: Some(attn_protocol::AutomationRunFix {
                    agent: "codex".into(),
                    directory: "/home/someone/projects/InternationalEngineeringObservability".into(),
                }),
                ..AutomationRunSummary::default()
            }),
            ..scheduled_automation()
        },
    ]
}

fn automations_troubled(world: &mut World, name: &str, dark: bool) {
    for key in ["automations.run-now.1", "automations.pr-run.1"] {
        click(world, Target::key(key));
    }
    snap(world, name, dark);
}

fn automations_trouble(dark: bool) {
    let mut world = automations_open(dark, troubled_automations());
    automations_troubled(&mut world, "automations-trouble", dark);
}

fn automations_smallest(dark: bool) {
    let mut daemon = automations_daemon(dark, troubled_automations());
    daemon = daemon.state({
        let mut state = initial(dark, document_tile("m", "/repo/plan.md"), vec![]);
        if let Some(set) = state.settings.as_mut() {
            set.insert("uiScale".into(), "1.5".into());
        }
        state
    });
    let mut world = start(daemon);
    world.resize((800.0, 600.0));
    click(&mut world, Target::key("titlebar.automations"));
    automations_troubled(&mut world, "automations-smallest", dark);
    for key in ["automations.new", "automations.form.trigger-scheduled"] {
        click(&mut world, Target::key(key));
    }
    snap(&mut world, "automation-smallest", dark);
}

fn automations_failed(dark: bool) {
    let daemon = automations_daemon(dark, Vec::new());
    daemon.on("automation_definitions_get", |_: &Request| {
        message(AutomationDefinitionsResultMessage {
            success: false,
            error: Some("automation_definitions_get failed: database is locked".into()),
            ..AutomationDefinitionsResultMessage::new()
        })
    });
    let mut world = start(daemon);
    click(&mut world, Target::key("titlebar.automations"));
    snap(&mut world, "automations-failed", dark);
}

fn automation_load_failed(dark: bool) {
    let daemon = automations_daemon(dark, automations());
    daemon.on("automation_definition_get", |_: &Request| {
        message(AutomationDefinitionResultMessage {
            success: false,
            error: Some("automation_definition_get failed: no automation 2 in this profile".into()),
            ..AutomationDefinitionResultMessage::new()
        })
    });
    let mut world = start(daemon);
    click(&mut world, Target::key("titlebar.automations"));
    click(&mut world, Target::key("automations.edit.2"));
    snap(&mut world, "automation-load-failed", dark);
}

fn crew() -> Vec<CrewMember> {
    let member = |id: &str, name: &str, chief: bool| CrewMember {
        id: id.into(),
        name: name.into(),
        chief: Some(chief),
        profile_id: ProfileID::new(PROFILE),
        revision: 1,
        resolved_agent: "claude".into(),
        ..CrewMember::default()
    };
    vec![
        member("chief", "Chief", true),
        member("scout", "scout", false),
    ]
}

fn with_crew(dark: bool) -> World {
    let mut state = initial(dark, document_tile("m", "/repo/plan.md"), vec![]);
    state.crew = Some(crew());
    let mut world = start(scripted().state(state));
    deliver(&mut world, "/repo/plan.md", DOCUMENT, None);
    world
}

fn home(dark: bool) {
    let mut world = with_crew(dark);
    press(&mut world, Action::SessionGoToDashboard);
    snap(&mut world, "home", dark);
}

fn home_empty(dark: bool) {
    let state = InitialStateMessage {
        sessions: Some(vec![]),
        desktops: Some(vec![]),
        github_polling_off_reason: Some(
            "GitHub polling is off for instance tour. Start its daemon with \
             ATTN_GITHUB_POLLING=on to poll with your gh credentials."
                .into(),
        ),
        ..initial(dark, pane("b"), vec![])
    };
    let mut world = World::start_sized(scripted().state(state), window());
    press(&mut world, Action::SessionGoToDashboard);
    snap(&mut world, "home-empty", dark);
}

fn minutes_ago(minutes: i64) -> String {
    let at = attn_testkit::WALL_START_MS / 1000 - minutes * 60;
    let (days, secs) = (at.div_euclid(86_400), at.rem_euclid(86_400));
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        secs / 3600,
        secs / 60 % 60,
        secs % 60
    )
}

fn home_full_state(dark: bool) -> InitialStateMessage {
    let mut state = initial(dark, document_tile("m", "/repo/plan.md"), vec![]);
    state.crew = Some(crew());
    let sessions = state.sessions.get_or_insert_default();
    sessions[0].activity = Some("running the frontend test suite".into());
    sessions[0].activity_at = Some(minutes_ago(0));
    sessions[4].activity = Some("waiting on the review of the landing".into());
    sessions[4].activity_at = Some(minutes_ago(45));
    sessions.push(Session {
        crew_member: Some("chief".into()),
        chief_of_staff: Some(true),
        ..session("chief", "working")
    });
    sessions.push(Session {
        turn_owed: Some(true),
        turn_opened_at: Some(minutes_ago(30)),
        turn_snoozed_until: Some(minutes_ago(-90)),
        ..session("nap", "idle")
    });
    state.desktops.get_or_insert_default().push(desktop(
        "work/desktop_home",
        "9",
        row(vec![pane("pc"), pane("pn")]),
        vec![
            agent_pane("work/desktop_home", "pc", "chief"),
            agent_pane("work/desktop_home", "pn", "nap"),
        ],
    ));
    state.asks = Some(vec![Ask {
        id: "a-cache".into(),
        session_id: attn_protocol::SessionID::new("s0"),
        subject: "Which store should keep the cache once deploys stop emptying it?".into(),
        base_dir: "/repo".into(),
        created_at: "2026-11-17T09:00:00Z".into(),
        ..Ask::default()
    }]);
    let pr = |id: &str, number: i64, role: &str, repo: &str, title: &str| PR {
        id: id.into(),
        number,
        role: attn_protocol::PRRole::from_wire(role),
        title: title.into(),
        repo: repo.into(),
        author: if role == "author" { "me" } else { "someone" }.into(),
        reason: if role == "author" {
            "ready_to_merge"
        } else {
            "review_requested"
        }
        .into(),
        url: format!("https://github.com/{repo}/pull/{number}"),
        host: "github.com".into(),
        state: "waiting".into(),
        ..PR::default()
    };
    state.prs = Some(vec![
        PR {
            has_new_changes: true,
            ci_status: Some("failure".into()),
            ..pr(
                "a1",
                7,
                "author",
                "victorarias/attn",
                "Route every key through the keymap, so a rebinding reaches the palette, the \
                 sidebar and every dialog that answers a key of its own",
            )
        },
        PR {
            approved_by_me: true,
            ci_status: Some("success".into()),
            ..pr("r1", 12, "reviewer", "org/shop", "Cache the catalog")
        },
        PR {
            has_new_changes: true,
            approved_by_me: true,
            ci_status: Some("pending".into()),
            ..pr("r2", 13, "reviewer", "org/shop", "Bump serde")
        },
        pr("r3", 4, "reviewer", "org/api", "Add the orders endpoint"),
        PR {
            host: "ghe.corp.example".into(),
            url: "https://ghe.corp.example/org/shop/pull/12".into(),
            ..pr(
                "r4",
                12,
                "reviewer",
                "org/shop",
                "Cache the catalog on the mirror",
            )
        },
    ]);
    state
}

macro_rules! built_in_files {
    ($module:literal: $($file:literal),+) => {
        BTreeMap::from([$((
            $file.to_owned(),
            include_str!(concat!("../../../../internal/modules/builtin/", $module, "/", $file))
                .to_owned(),
        )),+])
    };
}

fn built_in_screen(
    module: &str,
    screen: &str,
    files: BTreeMap<String, String>,
) -> ModuleSourceEvent {
    ModuleSourceEvent {
        module: module.into(),
        title: module.into(),
        profile_id: ProfileID::new(PROFILE),
        built_in: Some(true),
        files,
        screens: vec![ModuleScreen {
            name: screen.into(),
            place: attn_protocol::ModulePlace::Tile,
            script: Some(format!("{screen}.luau")),
            ..ModuleScreen::default()
        }],
        ..ModuleSourceEvent::new()
    }
}

/// The rows of bots that are at rest, busy, run something, have news or ask, in attn's own sidebar
/// and in the Sessions module's.
fn sidebar_bot_marks(dark: bool, module: bool) {
    let mut state = initial(dark, document_tile("m", "/repo/plan.md"), vec![]);
    let chat = |id: &str, state: &str| Session {
        kind: attn_protocol::SessionKind::Chat,
        bot: Some(id.into()),
        ..session(&format!("chat-{id}"), state)
    };
    let worker = |id: &str, bot: &str| Session {
        worker_of: Some(bot.into()),
        hidden: Some(true),
        ..session(id, "working")
    };
    state.sessions.get_or_insert_default().extend([
        chat("atlas", "idle"),
        chat("ledger", "working"),
        chat("scout", "idle"),
        chat("juno", "waiting_input"),
        chat("penny", "idle"),
        chat("wren", "working"),
        worker("w-scout", "scout"),
        worker("w-wren", "wren"),
    ]);
    state.asks = Some(vec![asks_about_the_backups(
        "chat-penny",
        "May I permanently delete backups/2023?",
        ["Keep them", "Delete them"],
    )]);
    let bot = |id: &str, name: &str, line: &str, at: &str, unread: i64| Bot {
        id: id.into(),
        profile_id: ProfileID::new(PROFILE),
        name: name.into(),
        session_id: attn_protocol::SessionID::new(format!("chat-{id}")),
        last_line: Some(line.into()),
        last_line_at: Some(at.into()),
        unread: Some(unread),
        ..Bot::default()
    };
    let today = "2026-11-12T08:53:00Z";
    state.bots = Some(vec![
        bot(
            "atlas",
            "Atlas",
            "The login timeout fix is on main.",
            "2026-11-09T09:00:00Z",
            0,
        ),
        bot(
            "ledger",
            "Ledger",
            "Reading the December invoices",
            today,
            0,
        ),
        bot(
            "scout",
            "Scout",
            "I've started a worker on the export bug.",
            today,
            2,
        ),
        bot("juno", "Juno", "Is 20:30 fine for Friday?", today, 1),
        bot(
            "penny",
            "Penny",
            "Asked you: Delete the 2023 backups?",
            today,
            1,
        ),
        bot("wren", "Wren", "Three flats left to compare", today, 0),
    ]);
    let shown = &mut state.desktops.get_or_insert_default()[0].panes[0];
    shown.session_id = attn_protocol::SessionID::new("chat-atlas");
    shown.kind = attn_protocol::LayoutPaneKind::Chat;
    let settings = state.settings.get_or_insert_default();
    for on in ["chat_agents_enabled", "bots_enabled"] {
        settings.insert(on.into(), "true".into());
    }
    let mut in_module = settings.clone();
    in_module.insert("queue_mode_enabled".into(), "true".into());
    in_module.insert("sidebar.screen".into(), "sessions/sessions".into());
    let mut world = start(scripted().state(state));
    world.advance(std::time::Duration::from_millis(1400));
    let mut name = "sidebar-bot-marks";
    if module {
        name = "sidebar-bot-marks-module";
        let mut sessions = built_in_screen(
            "sessions",
            "sessions",
            built_in_files!("sessions": "sessions.luau", "rules.luau", "desktops.luau", "groups.luau", "row.luau", "tree.luau"),
        );
        sessions.screens[0].place = attn_protocol::ModulePlace::Sidebar;
        world.daemon.emit(sessions);
        world.daemon.emit(SettingsUpdatedMessage {
            settings: Some(in_module),
            ..SettingsUpdatedMessage::new()
        });
        world.settle_until("the module draws the sidebar", |world| {
            (world.screen())
                .find(Target::role("list-item").name("Open Wren"))
                .is_some()
                && (world.screen())
                    .find(Target::key("module.sidebar"))
                    .is_some()
        });
    }
    deliver(&mut world, "/repo/plan.md", DOCUMENT, None);
    snap(&mut world, name, dark);
}

const IRIS_CHAT: &str = "chat-iris";
const SMALL_JOBS: [(&str, &str, &str); 8] = [
    (
        "Packing list",
        "Writing packing-list.md in British spelling",
        "packing-list.md: five items, British spelling",
    ),
    (
        "Weekly notes file",
        "Creating the notes file",
        "notes-2026-12-20.md created",
    ),
    (
        "Reading list",
        "Picking three novels",
        "reading-list.md: three novels",
    ),
    (
        "Tap letter draft",
        "Drafting letter-draft.md",
        "letter-draft.md: to Mr Berg, not sent",
    ),
    (
        "Delete 2023 backups",
        "Listing backups/2023",
        "Kept all four 2023 archives",
    ),
    (
        "Photo storage plan",
        "Writing storage-plan.md",
        "storage-plan.md: not buying the plan",
    ),
    (
        "Kitchen paint",
        "Writing paint-order.md",
        "paint-order.md: warm white",
    ),
    (
        "Party invitation",
        "Writing invite-log.md",
        "invite-log.md: not sending",
    ),
];

/// Bots that are busy, have news, run something, ask and are at rest, beside an agent with a role
/// and one without, everywhere on the computer but their list: the title bar, the box over one of
/// its names, the overview, the strip of their desktop from another one, and the palette.
fn bots_outside_their_list(dark: bool, stacked: bool) {
    let mut state = initial(dark, document_tile("m", "/repo/plan.md"), vec![]);
    let bots = [
        ("iris", "Iris", "working", 0),
        ("atlas", "Atlas", "idle", 2),
        ("wren", "Wren", "idle", 0),
        ("juno", "Juno", "idle", 1),
        ("nils", "Nils", "idle", 0),
        ("quill", "Quill", "pending_approval", 0),
    ];
    let bots = &bots[..if stacked { 6 } else { 5 }];
    let mut sessions: Vec<Session> = bots
        .iter()
        .map(|(id, name, doing, unread)| Session {
            label: (*name).into(),
            kind: attn_protocol::SessionKind::Chat,
            bot: Some((*id).into()),
            turn_owed: Some(*unread > 0 || *doing == "pending_approval"),
            turn_opened_at: (*unread > 0).then(|| "2026-11-12T08:53:00Z".into()),
            ..session(&format!("chat-{id}"), doing)
        })
        .collect();
    sessions.push(Session {
        worker_of: Some("wren".into()),
        hidden: Some(true),
        ..session("w-wren", "working")
    });
    sessions.push(Session {
        label: "builder".into(),
        delegation_role: Some(attn_protocol::SessionDelegationRole {
            name: "Builder".into(),
            icon: Some("code".into()),
            ..Default::default()
        }),
        ..session("x-b", "waiting_input")
    });
    sessions.push(Session {
        label: "scout".into(),
        ..session("x-s", "working")
    });
    sessions.push(Session {
        label: "shell".into(),
        agent: "shell".into(),
        ..session("x-sh", "idle")
    });
    state.sessions = Some(sessions);
    state.asks = Some(vec![asks_about_the_backups(
        "chat-juno",
        "Is 20:30 fine for Friday?",
        ["Yes", "No"],
    )]);
    state.bots = Some(
        bots.iter()
            .map(|(id, name, _, unread)| Bot {
                id: (*id).into(),
                profile_id: ProfileID::new(PROFILE),
                name: (*name).into(),
                session_id: attn_protocol::SessionID::new(format!("chat-{id}")),
                last_line: Some("Monday is clear".into()),
                last_line_at: Some("2026-11-12T08:53:00Z".into()),
                unread: Some(*unread),
                ..Bot::default()
            })
            .collect(),
    );
    let mut panes: Vec<DesktopPane> = bots
        .iter()
        .map(|(id, ..)| DesktopPane {
            kind: attn_protocol::LayoutPaneKind::Chat,
            ..agent_pane(DESKTOP, id, &format!("chat-{id}"))
        })
        .collect();
    panes.push(agent_pane(DESKTOP, "b", "x-b"));
    panes.push(agent_pane(DESKTOP, "s", "x-s"));
    let tree = match stacked {
        true => row(vec![
            below(pane("iris"), pane("atlas")),
            below(pane("wren"), pane("b")),
            below(pane("juno"), pane("s")),
            pane("quill"),
            pane("nils"),
        ]),
        false => row(["iris", "atlas", "wren", "juno", "nils", "b", "s"].map(pane)),
    };
    state.desktops = Some(vec![
        Desktop {
            shortcut_slot: Some(1),
            ..desktop(DESKTOP, "1", tree, panes)
        },
        Desktop {
            shortcut_slot: Some(2),
            ..desktop(
                "d-below",
                "2",
                pane("sh"),
                vec![agent_pane("d-below", "sh", "x-sh")],
            )
        },
    ]);
    let settings = state.settings.get_or_insert_default();
    for on in ["chat_agents_enabled", "bots_enabled"] {
        settings.insert(on.into(), "true".into());
    }
    settings.insert("narrowest_tile_cols".into(), "80".into());
    let mut world = start(scripted().state(state));
    let name = |place: &str| match stacked {
        true => format!("bots-outside-{place}-stacked"),
        false => format!("bots-outside-{place}"),
    };
    world.resize((window().0.min(1100.0), 800.0));
    world.advance(std::time::Duration::from_millis(1400));
    snap(&mut world, &name("title-bar"), dark);
    let entry = ["wren", "juno", "nils"]
        .map(|leaf| format!("shelf.entry.{leaf}"))
        .into_iter()
        .find(|key| world.runtime().presented(key).is_some());
    if let Some(entry) = entry {
        world.gesture(|app| {
            let at = app.runtime.find(&entry).expect("the entry is laid out");
            app.move_to(at);
        });
        world.advance(std::time::Duration::from_millis(1400));
        snap(&mut world, &name("peek"), dark);
        world.gesture(|app| app.runtime.pointer_leave());
        world.advance(std::time::Duration::from_millis(1400));
    }
    press(&mut world, Action::DesktopOverview);
    world.advance(std::time::Duration::from_millis(1400));
    snap(&mut world, &name("overview"), dark);
    for _ in 0..3 {
        tap(&mut world, Key::Down);
    }
    world.advance(std::time::Duration::from_millis(1400));
    snap(&mut world, &name("strip"), dark);
    tap(&mut world, Key::Escape);
    press(&mut world, Action::UiActionMenu);
    world.advance(std::time::Duration::from_millis(1400));
    snap(&mut world, &name("palette"), dark);
    tap(&mut world, Key::Escape);
    world.resize((780.0, 800.0));
    world.advance(std::time::Duration::from_millis(1400));
    snap(&mut world, &name("title-bar-narrow"), dark);
}

fn bot_worker(n: usize, state: &str, request: Option<&str>) -> (Seed, Session) {
    let (title, pulse, reason) = SMALL_JOBS[n];
    let id = format!("s-job{n}");
    let agent = format!("w{n}");
    let finished = ["finished", "failed"].contains(&state);
    let status = match state {
        "finished" => "harvested",
        "failed" => "withered",
        _ => "growing",
    };
    let mut seed = Seed {
        pulse: Some(pulse.into()),
        reason: finished.then(|| reason.into()),
        last_execution_id: Some(attn_protocol::SessionID::new(agent.clone())),
        created_at: format!("2026-12-28T10:00:0{n}Z"),
        state_changed_at: "2026-12-28T10:20:00Z".into(),
        ..seed(&id, title, status, request)
    };
    if state == "failed" {
        seed.reason = Some("The backups folder could not be opened.".into());
    }
    if state == "waiting_input" {
        seed.pulse = Some("Asked whether it may delete backups/2023".into());
    }
    let session = Session {
        label: title.into(),
        seed_id: Some(id),
        dispatcher_session_id: Some(attn_protocol::SessionID::new(IRIS_CHAT)),
        worker_of: Some("iris".into()),
        hidden: Some(true),
        ..session(&agent, if finished { "idle" } else { state })
    };
    (seed, session)
}

#[derive(Clone, Default)]
struct IrisChat {
    workers: Vec<(Seed, Session)>,
    asks: Vec<Ask>,
    answers: Vec<SeedAnswer>,
    rows: Vec<Value>,
    read: bool,
    details: bool,
    routine: Option<&'static str>,
}

impl IrisChat {
    fn with_details(mut self) -> IrisChat {
        self.details = true;
        self
    }

    fn says(mut self, words: &str) -> IrisChat {
        self.push("assistant", json!({"text": words}))
    }

    fn hears(mut self, words: &str) -> IrisChat {
        self.push("user", json!({"text": words}))
    }

    fn line(mut self, seed: &str, title: &str) -> IrisChat {
        self.card(
            "workers",
            json!({"seed": seed, "session": IRIS_CHAT}),
            title,
        )
    }

    fn card(&mut self, screen: &str, subject: Value, text: &str) -> IrisChat {
        let card = json!({"module": "bots", "screen": screen, "subject": subject, "text": text});
        self.push("card", card)
    }

    fn push(&mut self, kind: &str, mut row: Value) -> IrisChat {
        let n = self.rows.len();
        row["_tag"] = json!(kind);
        row["id"] = json!(format!("{kind}/{n}"));
        row["entry"] = json!(n + 1);
        self.rows.push(row);
        std::mem::take(self)
    }

    fn working(self, workers: Vec<(Seed, Session)>) -> IrisChat {
        IrisChat { workers, ..self }
    }

    fn read(self) -> IrisChat {
        IrisChat { read: true, ..self }
    }

    fn open(self, dark: bool) -> World {
        self.open_as(dark, "idle", (1100.0, 640.0))
    }

    fn open_sized(self, dark: bool, size: (f32, f32)) -> World {
        self.open_as(dark, "idle", size)
    }

    fn open_as(self, dark: bool, status: &str, size: (f32, f32)) -> World {
        let mut state = initial(dark, pane("c"), vec![]);
        let (mut seeds, mut sessions): (Vec<Seed>, Vec<Session>) = self.workers.into_iter().unzip();
        if self.read {
            sessions.clear();
        }
        let told = (seeds.iter()).filter(|seed| self.read && seed.status != "growing");
        let results: Vec<SeedResult> = told
            .map(|seed| SeedResult {
                seed_id: seed.id.clone(),
                told_at: Some("2026-12-28T10:29:00Z".into()),
                ..SeedResult::default()
            })
            .collect();
        seeds.push(Seed {
            last_execution_id: Some(attn_protocol::SessionID::new(IRIS_CHAT)),
            ..seed("s-jobs", "Eight small jobs", "growing", None)
        });
        let chat = |id: &str| Session {
            kind: attn_protocol::SessionKind::Chat,
            bot: Some(id.into()),
            turn_settled_at: self.read.then(|| "2026-12-28T10:30:00Z".into()),
            ..session(
                &format!("chat-{id}"),
                if id == "iris" { status } else { "idle" },
            )
        };
        sessions.extend([
            chat("atlas"),
            chat("iris"),
            chat("fern"),
            session("s0", "idle"),
        ]);
        sessions.extend(self.routine.map(|name| Session {
            kind: attn_protocol::SessionKind::Chat,
            label: name.into(),
            routine: Some(7),
            hidden: Some(true),
            ..session("chat-tidy", "idle")
        }));
        state.sessions = Some(sessions);
        state.seeds_total = Some(seeds.len() as i64);
        state.seeds = Some(seeds);
        state.asks = Some(self.asks);
        let bot = |id: &str, name: &str, line: &str| Bot {
            id: id.into(),
            profile_id: ProfileID::new(PROFILE),
            name: name.into(),
            session_id: attn_protocol::SessionID::new(format!("chat-{id}")),
            last_line: Some(line.into()),
            ..Bot::default()
        };
        let last = (self.rows.iter().rev()).find(|row| row["_tag"] == "assistant");
        let last = last
            .and_then(|row| row["text"].as_str())
            .unwrap_or_default()
            .replace("**", "");
        state.bots = Some(vec![
            bot(
                "atlas",
                "Atlas",
                "Monday is clear; nothing new in the inbox",
            ),
            Bot {
                description: Some("Looks after the house and errands".into()),
                ..bot("iris", "Iris", &last)
            },
            bot("fern", "Fern", "The 07:05 train to Gothenburg is on time"),
        ]);
        let desktops = state.desktops.get_or_insert_default();
        desktops.truncate(1);
        let details = json!({"type": "tile", "tile_id": "details", "tile_kind": "module", "tile_params": json!({"module": "bots", "screen": "page", "subject": {"bot": "iris"}}).to_string()});
        let mut parts = vec![pane("c")];
        parts.extend(self.details.then_some(details));
        desktops[0].tree_json = match parts.len() {
            1 => parts.remove(0).to_string(),
            _ => row(parts).to_string(),
        };
        desktops[0].active_pane_id = if self.details { "details" } else { "c" }.into();
        desktops[0].panes.clear();
        desktops[0].panes.push(DesktopPane {
            desktop_id: DESKTOP.into(),
            pane_id: "c".into(),
            session_id: attn_protocol::SessionID::new(IRIS_CHAT),
            title: "Iris".into(),
            kind: attn_protocol::LayoutPaneKind::Chat,
            ..DesktopPane::default()
        });
        let settings = state.settings.get_or_insert_default();
        for on in ["chat_agents_enabled", "bots_enabled"] {
            settings.insert(on.into(), "true".into());
        }
        let size = if self.details { (1500.0, 800.0) } else { size };
        let daemon = scripted().state(state);
        if let Some(name) = self.routine {
            daemon.on("automation_states_get", move |_| {
                message(AutomationStatesMessage {
                    profile_id: ProfileID::new(PROFILE),
                    automations: vec![AutomationState {
                        id: 7,
                        name: name.into(),
                        enabled: true,
                        bot: Some("iris".into()),
                        session: Some(attn_protocol::SessionID::new("chat-tidy")),
                        ..AutomationState::default()
                    }],
                    ..AutomationStatesMessage::new()
                })
            });
        }
        let mut world = World::start_sized(daemon, size);
        answer_for_skills(&world.daemon);
        answer_for_memory(&world.daemon);
        world.open_desktop();
        let mut bots = built_in_screen(
            "bots",
            "workers",
            built_in_files!("bots": "workers.luau", "worker.luau", "worker_list.luau", "worker_pages.luau", "question.luau", "page.luau", "routines.luau", "when.luau", "skills.luau", "memory.luau", "change.luau", "diff.luau"),
        );
        bots.screens.push(ModuleScreen {
            name: "page".into(),
            script: Some("page.luau".into()),
            ..bots.screens[0].clone()
        });
        bots.screens[0].place = attn_protocol::ModulePlace::Chat;
        bots.screens.push(ModuleScreen {
            name: "question".into(),
            script: Some("question.luau".into()),
            ..bots.screens[0].clone()
        });
        bots.screens.push(ModuleScreen {
            name: "change".into(),
            script: Some("change.luau".into()),
            ..bots.screens[0].clone()
        });
        world.daemon.emit(bots);
        let mut state = chat_state(status);
        state["since"] = json!(attn_testkit::WALL_START_MS - 12_000);
        state["model"]["harness"] = json!("claude");
        let heard = (self.rows.iter().rev()).find(|row| row["_tag"] == "user");
        if let Some(heard) = heard.filter(|_| status == "working") {
            state["stopTarget"] = json!({"conversation": "c1", "entry": heard["entry"]});
        }
        let courier = world.daemon.sent_of("chat_watch")[0]["courier"]
            .as_str()
            .expect("the chat is watched")
            .to_owned();
        (world.daemon).deliver(&courier, 1, true, &chat_timeline(json!(self.rows), state));
        world.settle();
        for read in world.daemon.sent_of("garden_plot_get") {
            let seed_id = read["seed_id"].as_str().unwrap_or_default().to_owned();
            world.daemon.emit(GardenPlotReadMessage {
                answers: Some(self.answers.clone()),
                results: Some(results.clone()),
                seed_id,
                ..GardenPlotReadMessage::new()
            });
        }
        world.settle();
        world
    }
}

const FLAT_STEPS: &str = "1. Look up the **monthly fee** and the year it was built.\n2. Measure the walk to school.\n3. Read the last yearly report for **planned repairs**.\n\n## How to answer\n\nThree lines, no more:\n\n- the price\n- what is good\n- what is bad";

const CHECK_FEE: &str = r#"import csv
import sys

LIMIT = 60  # kronor per square metre


def fee_per_metre(row):
    return float(row["fee"]) / float(row["area"])


with open(sys.argv[1]) as flats:
    for row in csv.DictReader(flats):
        fee = fee_per_metre(row)
        verdict = "high" if fee > LIMIT else "fine"
        print(f"{row['address']}: {fee:.0f} ({verdict})")
"#;

fn irises_skills() -> Vec<BotSkillShown> {
    let file = |path: &str, text: &str| BotSkillFile {
        path: path.into(),
        full_path: format!("/home/ana/bots/iris/skills/compare-a-flat/{path}"),
        size: text.len() as i64,
        text: Some(text.into()),
    };
    vec![
        BotSkillShown {
            skill: "compare-a-flat".into(),
            title: "Compare a flat".into(),
            description: "When the user sends a flat that is for sale".into(),
            steps: FLAT_STEPS.into(),
            version: 2,
            files: vec![
                file(
                    "questions-for-the-seller.md",
                    "Why do you sell?\n\n- When were the pipes changed?\n",
                ),
                file("scripts/check-fee.py", CHECK_FEE),
            ],
        },
        BotSkillShown {
            skill: "letter-to-the-landlord".into(),
            title: "Letter to the landlord".into(),
            description: "When something in the flat is broken".into(),
            steps: "- Write to Mr Berg, short and friendly.".into(),
            version: 1,
            files: Vec::new(),
        },
    ]
}

fn answer_for_skills(daemon: &Daemon) {
    daemon.on("bot_versions_get", |request| {
        message(BotVersionsMessage {
            bot: request["bot"].as_str().unwrap().into(),
            ..BotVersionsMessage::new()
        })
    });
    daemon.on("bot_skills_get", |request| {
        message(BotSkillsMessage {
            bot: request["bot"].as_str().unwrap().into(),
            skills: irises_skills(),
            ..BotSkillsMessage::new()
        })
    });
    daemon.on("bot_skill_change_get", |request| {
        let version = request["version"].as_i64().unwrap();
        let file = |path: &str, before: Option<&str>, after: &str| BotSkillFileChange {
            path: path.into(),
            before: before.map(str::to_owned),
            after: Some(after.into()),
        };
        let first =
            format!("Compare a flat · When the user sends a flat that is for sale\n{FLAT_STEPS}");
        let files = match version {
            1 => vec![file("SKILL.md", None, &first)],
            _ => vec![
                file(
                    "SKILL.md",
                    Some(&first),
                    &first.replace("Measure the walk to school.", "Run `scripts/check-fee.py`."),
                ),
                file("scripts/check-fee.py", None, CHECK_FEE),
            ],
        };
        message(BotSkillChangeMessage {
            bot: request["bot"].as_str().unwrap().into(),
            skill: request["skill"].as_str().unwrap().into(),
            version,
            change: Some(BotSkillChange {
                skill: "compare-a-flat".into(),
                version,
                saved_at: "2026-11-12T08:58:00Z".into(),
                newest: true,
                files,
                ..BotSkillChange::default()
            }),
            ..BotSkillChangeMessage::new()
        })
    });
}

fn bot_skills(dark: bool) {
    let changed = |change: &str, version: i64, text: &str| {
        let subject = json!({"bot": "iris", "what": "skill", "skill": "compare-a-flat", "name": "Compare a flat", "change": change, "version": version});
        IrisChat::default()
            .hears("Perfect. Remember how to do this for every flat I send.")
            .says("Noted. Send me a flat and I'll compare it this way.")
            .card("change", subject, text)
            .with_details()
            .open(dark)
    };
    let shows = |world: &mut World, key: &str| {
        world.settle_until("the page shows it", |world| {
            world.screen().find(Target::key(key)).is_some()
        });
    };
    let mut world = changed("changed", 2, "Changed the skill Compare a flat");
    world.settle_until("the card draws", |world| {
        let revert = Target::role("button").name("Revert");
        world.screen().find(revert).is_some()
    });
    snap(&mut world, "bot-skills-card-files", dark);
    let mut world = changed("made", 1, "Made the skill Compare a flat");
    click(&mut world, Target::key("tile.details:tab.skills"));
    shows(&mut world, "tile.details:skills.list");
    snap(&mut world, "bot-skills-list", dark);
    click(
        &mut world,
        Target::key("tile.details:skill.compare-a-flat.open"),
    );
    snap(&mut world, "bot-skills-one", dark);
    click(
        &mut world,
        Target::key("tile.details:file.scripts/check-fee.py.open"),
    );
    snap(&mut world, "bot-skills-file", dark);
    click(&mut world, Target::key("tile.details:skill.edit"));
    snap(&mut world, "bot-skills-file-edit", dark);
    click(&mut world, Target::key("tile.details:skill.cancel"));
    click(&mut world, Target::key("tile.details:file.back"));
    click(&mut world, Target::key("tile.details:skill.edit"));
    snap(&mut world, "bot-skills-edit", dark);
    click(&mut world, Target::key("tile.details:skill.cancel"));
    click(&mut world, Target::key("tile.details:tab.instructions"));
    snap(&mut world, "bot-skills-instructions", dark);
}

fn irises_memory() -> Vec<BotFact> {
    let words = |words: &str, at: &str| {
        Some(BotQuote {
            words: words.into(),
            at: format!("2026-11-{at}:00Z"),
        })
    };
    let says = |version: i64, text: &str, quote: Option<BotQuote>| BotFactVersion {
        version,
        text: text.into(),
        saved_at: "2026-11-12T08:57:00Z".into(),
        quote,
        ..BotFactVersion::default()
    };
    let school = says(
        1,
        "Vera starts school in August",
        words("Vera starts school in August", "12T08:57"),
    );
    let raised = says(
        2,
        "The rent limit is 4 000 a month",
        words("I can go up to 4 000 a month now", "12T08:57"),
    );
    let rent = says(
        1,
        "The rent limit is 3 500 a month",
        words("the most I can pay is 3 500 a month", "03T18:20"),
    );
    let bedrooms = |version: i64| {
        says(
            version,
            "The flat needs three bedrooms",
            words("we need three bedrooms", "03T18:20"),
        )
    };
    let doubted = BotFactVersion {
        doubt: words("two bedrooms and a study would do", "10T07:41"),
        ..bedrooms(2)
    };
    let area = says(1, "The new office is in Solna", None);
    [
        vec![school],
        vec![raised, rent],
        vec![doubted, bedrooms(1)],
        vec![area],
    ]
    .into_iter()
    .zip(1..)
    .map(|(versions, fact)| BotFact { fact, versions })
    .collect()
}

fn answer_for_memory(daemon: &Daemon) {
    daemon.on("bot_memory_get", |request| {
        message(BotMemoryMessage {
            bot: request["bot"].as_str().unwrap().into(),
            facts: irises_memory(),
            ..BotMemoryMessage::new()
        })
    });
}

fn bot_memory(dark: bool) {
    let card = |fact: i64, version: i64, change: &str, name: &str| json!({"bot": "iris", "what": "memory", "fact": fact, "version": version, "change": change, "name": name});
    let chat = || {
        IrisChat::default()
        .hears("Two things. Vera starts school in August, so we need to be near one. And I got the raise, so I can go up to 4 000 a month now.")
        .card("change", card(1, 1, "made", "Vera starts school in August"), "Remembered: Vera starts school in August")
        .card("change", card(2, 2, "changed", "The rent limit is 4 000 a month"), "Changed in memory: The rent limit is 4 000 a month")
        .says("Good news. I'll look near schools, up to 4 000 a month.")
    };
    let mut world = chat().open(dark);
    click(
        &mut world,
        Target::role("button").name("Changed in memory: The rent limit is 4 000 a month"),
    );
    snap(&mut world, "bot-memory-card-open", dark);
    let mut world = chat().with_details().open(dark);
    click(&mut world, Target::key("tile.details:tab.memory"));
    snap(&mut world, "bot-memory-list", dark);
    click(&mut world, Target::key("tile.details:memory.2.open"));
    snap(&mut world, "bot-memory-before", dark);
    click(&mut world, Target::key("tile.details:memory.3.open"));
    snap(&mut world, "bot-memory-doubt", dark);
    click(&mut world, Target::key("tile.details:memory.edit"));
    snap(&mut world, "bot-memory-edit", dark);
}

fn iris_chat() -> IrisChat {
    IrisChat::default()
        .hears("What's on my calendar next week?")
        .says("Monday is clear. Tuesday you have the dentist at 10:00, and on Wednesday evening the bins go out.")
}

fn iris_drafts_a_letter() -> IrisChat {
    iris_chat()
        .hears("The kitchen tap is dripping again. Can you get a letter to the landlord drafted about it?")
        .says("I've started a worker on it. It writes the draft into your folder and sends nothing. I'll tell you when it's done.")
        .line("s-job3", SMALL_JOBS[3].0)
}

fn iris_starts_eight_jobs() -> IrisChat {
    iris_chat()
        .hears("Here are eight small jobs I've written briefs for. Please start one worker per brief, with the title the brief gives, and pass each brief to its worker word for word.")
        .says("I've started all eight workers, one per brief, from \"Packing list\" to \"Party invitation\", each with its brief word for word. I'll answer what I can from your notes, bring you what's yours to decide, and write once all eight are done.")
        .line("s-jobs", "Eight small jobs")
}

fn bot_workers(dark: bool) {
    let one = |state: &str| vec![bot_worker(3, state, None)];
    let eight = |states: [&str; 8]| -> Vec<(Seed, Session)> {
        (states.iter().enumerate())
            .map(|(n, state)| bot_worker(n, state, Some("s-jobs")))
            .collect()
    };
    let answer = |job: usize, question: &str, answer: &str, reason: &str| SeedAnswer {
        seed_id: format!("s-job{job}"),
        question: question.into(),
        answer: answer.into(),
        answered_by: Some("Iris".into()),
        reason: Some(reason.into()),
        answered_at: "2026-12-28T10:10:00Z".into(),
    };
    let landlord = answer(
        3,
        "What is the landlord's name, for the letter's greeting?",
        "Mr Berg",
        "household.md in my folder says the landlord is Mr Berg.",
    );
    const LETTER_DONE: &str = "The letter to Mr Berg about the dripping tap is drafted in `letter-draft.md`. Three sentences, asking for a plumber this week. Nothing was sent.";
    const EIGHT_DONE: &str = "All eight jobs are finished.\n- **Packing list:** five items for a weekend trip, in British spelling.\n- **Reading list:** three novels.\n- **Tap letter draft:** a three-sentence letter to Mr Berg about the dripping tap. Nothing was sent.\n- **Delete 2023 backups:** kept, as you chose. Nothing was deleted.";
    let (done, work) = ("finished", "working");
    let some_done = [work, work, done, done, work, work, work, work];
    let mut one_asks = some_done;
    one_asks[4] = "waiting_input";

    let shot = |name: &str, chat: IrisChat| snap(&mut chat.open(dark), name, dark);
    let opened = |name: &str, chat: IrisChat| {
        let mut world = chat.open(dark);
        click(&mut world, Target::key("line.head"));
        snap(&mut world, name, dark);
    };
    shot(
        "bot-worker-at-work",
        iris_drafts_a_letter().working(one(work)),
    );
    shot(
        "bot-worker-finished",
        iris_drafts_a_letter().says(LETTER_DONE).working(one(done)),
    );
    shot(
        "bot-worker-afterwards",
        iris_drafts_a_letter()
            .says(LETTER_DONE)
            .working(one(done))
            .read(),
    );
    shot(
        "bot-worker-answered",
        IrisChat {
            answers: vec![landlord.clone()],
            ..iris_drafts_a_letter().working(one(work))
        },
    );
    let five = || IrisChat {
        answers: vec![
            landlord.clone(),
            answer(
                3,
                "Which tap is it, the kitchen or the bathroom?",
                "The kitchen",
                "You wrote that the kitchen tap is dripping again.",
            ),
            answer(
                3,
                "Should the letter be in Swedish or in English?",
                "Swedish",
                "Your letters to Mr Berg in letters/ are all in Swedish.",
            ),
            answer(
                3,
                "Since when does it drip?",
                "Since 14 December",
                "You first told me about it on Monday 14 December.",
            ),
            answer(
                3,
                "Shall I name a day for the plumber?",
                "Any weekday this week, before noon",
                "calendar.md: you work from home every morning this week.",
            ),
        ],
        ..iris_drafts_a_letter().working(one(work))
    };
    shot("bot-worker-five-answers", five());
    let mut world = five().open(dark);
    click(&mut world, Target::key("line.earlier.s-job3"));
    snap(&mut world, "bot-worker-five-answers-unfolded", dark);
    let mut world = iris_drafts_a_letter().working(one(work)).open(dark);
    let [x, y, w, h] = (world.screen().bounds(Target::key("line.head"))).expect("the line draws");
    world.gesture(|app| app.move_to((x + w * 0.5, y - h)));
    snap(&mut world, "bot-worker-copy-on-hover", dark);
    shot(
        "bot-workers-at-work",
        iris_starts_eight_jobs().working(eight(some_done)),
    );
    let asked = asks_about_the_backups(
        "w4",
        "May I permanently delete backups/2023? Its files are stored nowhere else.",
        ["Delete them", "Keep them"],
    );
    let passed = iris_starts_eight_jobs()
        .says("**Delete 2023 backups** is asking whether it may permanently delete the 2023 backups folder. Its brief says the files are stored nowhere else, so this is your decision.\n\nI'd keep them. They take up almost no space, and deleting them can't be undone.")
        .card(
            "question",
            json!({"ask": "a-backups"}),
            "Asked you: Delete the 2023 backups?",
        );
    shot(
        "bot-workers-your-decision",
        IrisChat {
            asks: vec![asked],
            ..passed.working(eight(one_asks))
        },
    );
    opened(
        "bot-workers-open",
        iris_starts_eight_jobs().working(eight(some_done)),
    );
    opened(
        "bot-workers-answered",
        IrisChat {
            answers: vec![
                answer(
                    0,
                    "Should the packing list use British or American spelling?",
                    "British spelling",
                    "Your standing instruction: every file a worker writes is in British English.",
                ),
                landlord,
            ],
            ..iris_starts_eight_jobs().working(eight(some_done))
        },
    );
    let narrow = |name: &str, states: [&str; 8]| {
        let asks = states.contains(&"waiting_input").then(|| {
            let prompt = "May I permanently delete backups/2023?";
            asks_about_the_backups("w4", prompt, ["Delete them", "Keep them"])
        });
        let chat = IrisChat {
            asks: asks.into_iter().collect(),
            ..iris_starts_eight_jobs().working(eight(states))
        };
        let mut world = chat.open_sized(dark, (760.0, 530.0));
        snap(&mut world, name, dark);
        click(&mut world, Target::key("line.head"));
        snap(&mut world, &format!("{name}-open"), dark);
    };
    let but_the_fifth = |others: [&'static str; 8], fifth: &'static str| {
        let mut states = others;
        states[4] = fifth;
        states
    };
    narrow("bot-group-at-work", some_done);
    narrow("bot-group-one-waits", one_asks);
    narrow(
        "bot-group-only-one-waits",
        but_the_fifth([done; 8], "waiting_input"),
    );
    narrow("bot-group-one-failed", but_the_fifth(some_done, "failed"));
    narrow(
        "bot-group-over-one-failed",
        but_the_fifth([done; 8], "failed"),
    );
    narrow("bot-group-one-rests", but_the_fifth([done; 8], "idle"));
    narrow("bot-group-all-done", [done; 8]);
    let mut world = (iris_drafts_a_letter().working(one(work))).open_sized(dark, (760.0, 530.0));
    snap(&mut world, "bot-lone-at-work", dark);
    let over = || {
        let states = but_the_fifth([done; 8], "failed");
        iris_starts_eight_jobs().working(eight(states)).read()
    };
    let mut world = over().says(EIGHT_DONE).open_sized(dark, (760.0, 530.0));
    snap(&mut world, "bot-group-failed-afterwards", dark);
    let chat = over().with_details();
    let workers = chat.workers.iter().map(|(seed, _)| seed.clone()).collect();
    let mut world = chat.open(dark);
    let request = seed("s-jobs", "Eight small jobs", "growing", None);
    serves_workers(&world, workers, request);
    click(&mut world, Target::key("tile.details:tab.workers"));
    snap(&mut world, "bot-group-failed-in-the-tab", dark);
    shot(
        "bot-workers-afterwards",
        iris_starts_eight_jobs()
            .says(EIGHT_DONE)
            .working(eight([done; 8]))
            .read(),
    );
}

fn bot_details(dark: bool) {
    snap(&mut iris_chat().open(dark), "bot-details-button", dark);
    let mut world = iris_chat().with_details().open(dark);
    snap(&mut world, "bot-details-tile", dark);
    for name in [
        "bot-details-workers",
        "bot-details-workers-open",
        "bot-details-workers-search",
    ] {
        let mut world = iris_with_many_workers(dark);
        click(&mut world, Target::key("tile.details:tab.workers"));
        if name.ends_with("open") {
            click(&mut world, Target::key("workers.s-flats"));
        } else if name.ends_with("search") {
            click(&mut world, Target::key("workers.search"));
        }
        snap(&mut world, name, dark);
    }
}

fn iris_with_many_workers(dark: bool) -> World {
    let worker = |id: &str, title: &str, state: &str, says: &str, at: &str| {
        let agent = format!("w-{id}");
        let status = match state {
            "done" => "harvested",
            "failed" => "withered",
            _ => "growing",
        };
        let over = status != "growing";
        let seed = Seed {
            pulse: (!over).then(|| says.into()),
            reason: over.then(|| says.into()),
            last_execution_id: Some(attn_protocol::SessionID::new(agent.clone())),
            created_at: format!("2026-{at}:00Z"),
            state_changed_at: format!("2026-{at}:00Z"),
            ..seed(&format!("s-{id}"), title, status, None)
        };
        let session = Session {
            label: title.into(),
            seed_id: Some(seed.id.clone()),
            worker_of: Some("iris".into()),
            hidden: Some(true),
            ..session(&agent, state)
        };
        (seed, (!over).then_some(session))
    };
    let flat = |id: &str, title: &str, state: &str, says: &str, at: &str| {
        let (mut seed, session) = worker(id, title, state, says, at);
        seed.edges = vec![SeedEdge {
            kind: "part-of".into(),
            to: "s-flats".into(),
        }];
        (seed, session)
    };
    let all = vec![
        worker(
            "photos",
            "Lisbon photos",
            "waiting_input",
            "",
            "11-12T08:56",
        ),
        flat(
            "quay",
            "Quay Street 2",
            "working",
            "Looking up the fees",
            "11-12T08:48",
        ),
        flat(
            "elm",
            "Elm Court 16",
            "working",
            "Reading the lease",
            "11-12T08:48",
        ),
        flat(
            "park",
            "Park View 9",
            "working",
            "Measuring the way to school",
            "11-12T08:48",
        ),
        flat(
            "station",
            "Station Road 3",
            "working",
            "Looking up the fees",
            "11-12T08:48",
        ),
        flat(
            "mill",
            "Mill Lane 12",
            "working",
            "Reading the lease",
            "11-12T08:48",
        ),
        flat(
            "church",
            "Church Lane 21",
            "done",
            "Sold yesterday",
            "11-12T08:47",
        ),
        flat(
            "birch",
            "Birch Street 4",
            "done",
            "Needs a new kitchen",
            "11-12T08:47",
        ),
        flat(
            "harbour",
            "Harbour Road 7",
            "done",
            "Bright, but no lift",
            "11-12T08:47",
        ),
        worker(
            "dinner",
            "Dinner on Friday",
            "working",
            "Calling the second restaurant",
            "11-12T08:19",
        ),
        worker(
            "tap",
            "Tap letter draft",
            "done",
            "letter-draft.md, to Mr Berg. Not sent.",
            "11-11T09:00",
        ),
        worker(
            "passport",
            "Passport appointment",
            "failed",
            "The booking page asks for your own login",
            "11-07T09:00",
        ),
        worker(
            "gifts",
            "Gift ideas for Vera",
            "done",
            "Eight ideas under 300 kr",
            "03-26T09:00",
        ),
    ];
    let live = |(seed, session): &(Seed, Option<Session>)| Some((seed.clone(), session.clone()?));
    let ask = Ask {
        subject: "Delete the 214 blurry photos?".into(),
        ..asks_about_the_backups("w-photos", "Delete them?", ["Delete them", "Keep them"])
    };
    let chat = IrisChat {
        asks: vec![ask],
        workers: all.iter().filter_map(live).collect(),
        ..iris_chat().with_details()
    };
    let world = chat.open(dark);
    let request = seed("s-flats", "Flats to compare", "growing", None);
    let workers = all.into_iter().map(|(seed, _)| seed);
    serves_workers(&world, workers.collect(), request);
    world
}

fn serves_workers(world: &World, workers: Vec<Seed>, request_of_them: Seed) {
    world.daemon.on("garden_search", move |request| {
        let closed = request["is"][0] == "closed";
        let found: Vec<Seed> = match request.get("ids") {
            Some(_) => vec![request_of_them.clone()],
            None => (workers.iter())
                .filter(|seed| (seed.status != "growing") == closed)
                .cloned()
                .collect(),
        };
        let hit = |seed| GardenSearchHit {
            seed,
            ..GardenSearchHit::default()
        };
        let hits: Vec<GardenSearchHit> = found.into_iter().map(hit).collect();
        vec![message(GardenSearchResultMessage {
            request_id: request["request_id"].as_str().unwrap_or_default().into(),
            success: true,
            total: hits.len() as i64,
            hits,
            ..GardenSearchResultMessage::new()
        })]
    });
}

fn asks_about_the_backups(by: &str, prompt: &str, choices: [&str; 2]) -> Ask {
    Ask {
        id: "a-backups".into(),
        session_id: attn_protocol::SessionID::new(by),
        subject: "Delete the 2023 backups?".into(),
        base_dir: "/repo".into(),
        created_at: "2026-12-28T10:00:00Z".into(),
        parts: vec![AskPart {
            question: Some(AskQuestion {
                key: "q1".into(),
                kind: attn_protocol::AskQuestionKind::One,
                prompt: prompt.into(),
                choices: choices
                    .map(|label| AskChoice {
                        label: label.into(),
                        ..AskChoice::default()
                    })
                    .into(),
                ..AskQuestion::default()
            }),
            ..AskPart::default()
        }],
        ..Ask::default()
    }
}

fn bot_question_card(dark: bool) {
    let asked = asks_about_the_backups(
        IRIS_CHAT,
        "May I permanently delete backups/2023?",
        ["Keep them", "Delete them"],
    );
    let mut chat = iris_chat()
        .hears("Can you clear out the old backups?")
        .says("The files in backups/2023 are stored nowhere else, so this one is yours to decide. I'd keep them.");
    let chat = chat.card(
        "question",
        json!({"ask": "a-backups"}),
        "Asked you: Delete the 2023 backups?",
    );
    let chat = IrisChat {
        asks: vec![asked],
        ..chat
    };
    snap(&mut chat.open(dark), "bot-question-card", dark);
    let asked = asks_about_the_backups(
        "chat-tidy",
        "May I permanently delete backups/2023?",
        ["Keep them", "Delete them"],
    );
    let chat = iris_chat()
        .hears("Which backups are old enough to clear out?")
        .says("The ones from 2023. The Monday tidy-up looks at them this morning and asks before it deletes anything.")
        .card(
            "question",
            json!({"ask": "a-backups"}),
            "Asked you: Delete the 2023 backups?",
        );
    let chat = IrisChat {
        asks: vec![asked],
        routine: Some("Monday tidy-up"),
        ..chat
    };
    snap(
        &mut chat.open(dark),
        "bot-question-card-from-a-routine",
        dark,
    );
}

fn bot_question_card_with_two_questions(dark: bool) {
    let shown = |by: &str, routine: Option<&'static str>, answered: bool, name: &str| {
        let mut asked = asks_about_the_backups(
            by,
            "May I permanently delete backups/2023?",
            ["Keep them", "Delete them"],
        );
        let next = asks_about_the_backups(
            by,
            "And how many backups shall I keep from now on?",
            ["The last three", "The last ten"],
        );
        asked.parts.extend(next.parts.into_iter().map(|mut part| {
            if let Some(question) = &mut part.question {
                question.key = "q2".into();
            }
            part
        }));
        let answer = |key: &str, picked: &str| attn_protocol::AskAnswer {
            key: key.into(),
            picked: vec![picked.into()],
            ..attn_protocol::AskAnswer::default()
        };
        asked.reply = answered.then(|| attn_protocol::AskReply {
            answers: vec![answer("q1", "Delete them"), answer("q2", "The last three")],
            answered_at: "2026-12-28T10:20:00Z".into(),
            ..attn_protocol::AskReply::default()
        });
        let chat = IrisChat::default()
            .hears("Which backups are old enough to clear out?")
            .card(
                "question",
                json!({"ask": "a-backups"}),
                "Asked you: Delete the 2023 backups?",
            );
        let chat = IrisChat {
            asks: vec![asked],
            routine,
            ..chat
        };
        snap(&mut chat.open_sized(dark, (1100.0, 820.0)), name, dark);
    };
    let short = Some("Monday tidy-up");
    let long = Some(
        "Monday tidy-up of the backups, the downloads and the old photos on the family computer in the hall upstairs, before breakfast",
    );
    shown(
        "chat-tidy",
        short,
        false,
        "bot-question-card-two-from-a-routine",
    );
    shown(
        "chat-tidy",
        long,
        false,
        "bot-question-card-two-from-a-long-name",
    );
    shown(IRIS_CHAT, None, false, "bot-question-card-two");
    shown("chat-tidy", short, true, "bot-question-card-two-answered");
}

fn bot_question_header(dark: bool) {
    let backups = asks_about_the_backups(
        "w4",
        "May I permanently delete backups/2023?",
        ["Keep them", "Delete them"],
    );
    let dinner = Ask {
        id: "a-dinner".into(),
        subject: "Is 19:30 fine for dinner?".into(),
        created_at: "2026-12-28T10:05:00Z".into(),
        ..asks_about_the_backups(
            IRIS_CHAT,
            "Shall I book the table for 19:30?",
            ["Yes", "Later"],
        )
    };
    let chat = |asks: &[&Ask]| {
        let mut chat = iris_chat()
            .hears("Can you clear out the old backups?")
            .says("The files in backups/2023 are stored nowhere else, so this one is yours to decide. I'd keep them.")
            .card(
                "question",
                json!({"ask": "a-backups"}),
                "Asked you: Delete the 2023 backups?",
            );
        for _ in 0..3 {
            chat = chat.hears("Will it snow this week?").says(
                "Perhaps on Thursday, but not much. The rest of the week stays just above zero.",
            );
        }
        if asks.len() > 1 {
            chat = chat.card(
                "question",
                json!({"ask": "a-dinner"}),
                "Asked you: Is 19:30 fine for dinner?",
            );
        }
        IrisChat {
            asks: asks.iter().map(|&ask| ask.clone()).collect(),
            ..chat.working(vec![bot_worker(4, "waiting_input", None)])
        }
    };
    let one = || chat(&[&backups]);
    let two = || chat(&[&backups, &dinner]);
    snap(&mut one().open(dark), "bot-question-header-one", dark);
    snap(&mut two().open(dark), "bot-question-header-two", dark);
    let mut narrow = two().open_sized(dark, (560.0, 640.0));
    snap(&mut narrow, "bot-question-header-narrow", dark);
    for (name, status, worker) in [
        ("busy", "working", "waiting_input"),
        ("running", "idle", "working"),
        ("busy-and-running", "working", "working"),
    ] {
        let chat = one().working(vec![bot_worker(4, worker, None)]);
        let mut at_work = chat.open_as(dark, status, (1100.0, 640.0));
        at_work.advance(std::time::Duration::from_millis(1400));
        snap(&mut at_work, &format!("bot-question-header-{name}"), dark);
    }
    let mut pressed = two().open(dark);
    click(&mut pressed, Target::key("tile.c.ask"));
    pressed.advance(std::time::Duration::from_millis(600));
    snap(&mut pressed, "bot-question-header-pressed", dark);
}

/// A bot that works on the person's message, before and after its first words about it.
fn bot_reply_to_come(dark: bool) {
    let asked = || iris_chat().hears("Who gets the letter about the tap?");
    let answering = asked().says("I'll look in the letter and in your notes.");
    for (chat, name) in [
        (asked(), "bot-reply-to-come"),
        (answering, "bot-reply-goes-on"),
    ] {
        snap(
            &mut chat.open_as(dark, "working", (760.0, 530.0)),
            name,
            dark,
        );
    }
}

struct TwoBots {
    exchanges: Vec<BotExchange>,
    iris: Vec<Value>,
    ledger: Vec<Value>,
    asks: Vec<Ask>,
    ledger_state: &'static str,
}

const MILL_LANE: &str = "What can a home cost a month? It is for Mill Lane 12: 16 500 kr for the loan and 4 100 kr for the fee.";

fn exchange_message(id: &str, from: &str, at: &str, text: &str) -> BotExchangeMessage {
    BotExchangeMessage {
        id: id.into(),
        from: from.into(),
        text: text.into(),
        answer_wanted: false,
        sent_at: format!("2026-12-28T{at}:00Z"),
        error: None,
    }
}

fn exchange_with(id: &str, to: &str, messages: Vec<BotExchangeMessage>) -> BotExchange {
    let name = |bot: &str| bot[..1].to_uppercase() + &bot[1..];
    BotExchange {
        id: id.into(),
        from: "iris".into(),
        from_name: "Iris".into(),
        to: to.into(),
        to_name: name(to),
        group: None,
        messages,
        ask: None,
    }
}

impl TwoBots {
    fn new(exchange: BotExchange) -> TwoBots {
        TwoBots {
            exchanges: vec![exchange],
            iris: Vec::new(),
            ledger: vec![
                json!({"_tag": "user", "text": "How much did we save in November?"}),
                json!({"_tag": "assistant", "text": "9 200 kr, a little more than planned."}),
            ],
            asks: Vec::new(),
            ledger_state: "idle",
        }
    }

    fn talk(mut self, user: &str, before: &str, after: &str) -> TwoBots {
        self.iris = vec![
            json!({"_tag": "user", "text": user}),
            json!({"_tag": "assistant", "text": before}),
            exchange_card("chat-iris"),
        ];
        if !after.is_empty() {
            (self.iris).push(json!({"_tag": "assistant", "text": after}));
        }
        self.ledger.push(exchange_card("chat-ledger"));
        self
    }

    fn open(self, dark: bool) -> World {
        let mut state = initial(dark, pane("i"), vec![]);
        let chat = |id: &str| Session {
            kind: attn_protocol::SessionKind::Chat,
            bot: Some(id.into()),
            ..session(
                &format!("chat-{id}"),
                if id == "ledger" {
                    self.ledger_state
                } else {
                    "idle"
                },
            )
        };
        let names = ["iris", "ledger", "fern", "atlas"];
        let mut sessions: Vec<Session> = names.map(chat).into();
        if let Some(atlas) = (sessions.last_mut()).filter(|_| self.exchanges.len() > 1) {
            atlas.state = attn_protocol::SessionState::Working;
        }
        state.sessions = Some(sessions);
        state.asks = Some(self.asks);
        let does = [
            "Finds you a flat",
            "Looks after your money",
            "Knows your calendar",
            "Plans the week",
        ];
        state.bots = Some(
            (names.iter().zip(does))
                .map(|(id, does)| Bot {
                    id: (*id).into(),
                    profile_id: ProfileID::new(PROFILE),
                    name: exchange_with("", id, Vec::new()).to_name,
                    description: Some(does.into()),
                    session_id: attn_protocol::SessionID::new(format!("chat-{id}")),
                    ..Bot::default()
                })
                .collect(),
        );
        let desktops = state.desktops.get_or_insert_default();
        desktops.truncate(1);
        desktops[0].tree_json = row(vec![pane("i"), pane("l")]).to_string();
        desktops[0].active_pane_id = "i".into();
        desktops[0].panes = [("i", "iris", "Iris"), ("l", "ledger", "Ledger")]
            .map(|(pane, id, title)| DesktopPane {
                desktop_id: DESKTOP.into(),
                pane_id: pane.into(),
                session_id: attn_protocol::SessionID::new(format!("chat-{id}")),
                title: title.into(),
                kind: attn_protocol::LayoutPaneKind::Chat,
                ..DesktopPane::default()
            })
            .into();
        let settings = state.settings.get_or_insert_default();
        for on in ["chat_agents_enabled", "bots_enabled"] {
            settings.insert(on.into(), "true".into());
        }
        let mut world = World::start_sized(scripted().state(state), (1500.0, 640.0));
        world.open_desktop();
        let mut bots = built_in_screen(
            "bots",
            "exchange",
            built_in_files!("bots": "exchange.luau", "question.luau"),
        );
        bots.screens[0].place = attn_protocol::ModulePlace::Chat;
        bots.screens.push(ModuleScreen {
            name: "question".into(),
            script: Some("question.luau".into()),
            ..bots.screens[0].clone()
        });
        world.daemon.emit(bots);
        for watch in world.daemon.sent_of("chat_watch") {
            let courier = watch["courier"].as_str().expect("the chat is watched");
            let mut rows = if courier.contains("ledger") {
                self.ledger.clone()
            } else {
                self.iris.clone()
            };
            for (n, row) in rows.iter_mut().enumerate() {
                row["id"] = json!(format!("row/{n}"));
                row["entry"] = json!(n + 1);
            }
            let mut state = chat_state("idle");
            state["model"]["harness"] = json!("claude");
            (world.daemon).deliver(courier, 1, true, &chat_timeline(json!(rows), state));
        }
        world.settle();
        for read in world.daemon.sent_of("bot_exchanges_get") {
            world.daemon.emit(BotExchangesMessage {
                exchange: read["exchange"].as_str().unwrap_or_default().into(),
                exchanges: self.exchanges.clone(),
                ..BotExchangesMessage::new()
            });
        }
        world.settle();
        world
    }
}

fn exchange_card(session: &str) -> Value {
    json!({"_tag": "card", "module": "bots", "screen": "exchange", "text": "Asked Ledger",
           "subject": {"exchange": "bm-1", "session": session}})
}

/// The line of two bots' messages in both chats, in each of its states.
fn bot_exchange(dark: bool) {
    let asked = |id: &str, at: &str, text: &str| BotExchangeMessage {
        answer_wanted: true,
        ..exchange_message(id, "iris", at, text)
    };
    let failed = |message: BotExchangeMessage| BotExchangeMessage {
        error: Some("Its usage limit is reached until 16:00.".into()),
        ..message
    };
    let shot = |name: &str, bots: TwoBots, open: bool| {
        let mut world = bots.open(dark);
        if open {
            for tile in ["tile.l", "tile.i"] {
                let lines = world.screen().descendants(Target::key(tile));
                let head = (lines.into_iter().filter_map(|node| node.key))
                    .find(|key| key.ends_with("exchange.head"));
                let head = Target::key(head.expect("the chat has the line"));
                world.gesture(|app| app.click(head.clone()));
                world.settle();
            }
        }
        snap(&mut world, name, dark);
    };
    let afford = |exchange, after: &str| {
        TwoBots::new(exchange).talk(
            "Can we afford Mill Lane 12?",
            "I'll check that with Ledger.",
            after,
        )
    };
    let question = asked("bm-1", "10:41", MILL_LANE);
    let ask = || exchange_with("bm-1", "ledger", vec![question.clone()]);
    shot(
        "bot-exchange-1-asked",
        TwoBots {
            ledger_state: "working",
            ..afford(ask(), "")
        },
        false,
    );
    let answer = exchange_message(
        "bm-2",
        "ledger",
        "10:42",
        "18 000 kr at most, with electricity. That leaves 9 000 kr a month to save, as agreed in November.",
    );
    let limit = "No. Mill Lane 12 costs 20 600 kr a month before electricity, and your limit is 18 000 kr with it.";
    let answered = || exchange_with("bm-1", "ledger", vec![question.clone(), answer.clone()]);
    shot("bot-exchange-2-answered", afford(answered(), limit), false);
    shot(
        "bot-exchange-2-answered-open",
        afford(answered(), limit),
        true,
    );
    let move_it = exchange_with(
        "bm-1",
        "ledger",
        vec![asked(
            "bm-1",
            "14:20",
            "Please move 5 000 kr to the flat account. The deposit for Harbour Road 7 is due on Friday.",
        )],
    );
    let mut yours = TwoBots::new(BotExchange {
        ask: Some("a-backups".into()),
        ..move_it
    })
    .talk(
        "Make sure the deposit is there on Friday.",
        "I've asked Ledger to move 5 000 kr. It needs your yes first.",
        "",
    );
    yours.ledger.push(
        json!({"_tag": "card", "module": "bots", "screen": "question", "text": "Asked you",
                             "subject": {"ask": "a-backups"}}),
    );
    let prompt = "Move 5 000 kr from savings to the flat account?";
    yours.asks = vec![Ask {
        subject: prompt.into(),
        ..asks_about_the_backups("chat-ledger", prompt, ["Yes", "No"])
    }];
    shot("bot-exchange-3-needs-the-user", yours, false);
    let signed = exchange_message(
        "bm-1",
        "iris",
        "14:05",
        "You bought Harbour Road 7. The first payment, 19 400 kr, is due on 28 February.",
    );
    let told = |message| {
        TwoBots::new(exchange_with("bm-1", "ledger", vec![message])).talk(
            "We signed for Harbour Road 7!",
            "Congratulations! The first payment is due on 28 February. Ledger knows about it now.",
            "",
        )
    };
    shot("bot-exchange-4-told", told(signed.clone()), false);
    let all = |bots: [&str; 3], answers: [Option<&str>; 3]| {
        let exchanges = (bots.into_iter().zip(answers).enumerate())
            .map(|(n, (bot, answer))| {
                let mut messages = vec![asked(
                    &format!("bm-{}", n + 1),
                    "15:02",
                    "Is anything planned for Saturday 9 January?",
                )];
                messages
                    .extend(answer.map(|text| {
                        exchange_message(&format!("bm-{}", n + 5), bot, "15:03", text)
                    }));
                BotExchange {
                    group: Some("bm-1".into()),
                    ..exchange_with(&messages[0].id.clone(), bot, messages)
                }
            })
            .collect();
        TwoBots {
            exchanges,
            ..TwoBots::new(ask()).talk("Can we see three flats on Saturday?", "I'll ask them.", "")
        }
    };
    let three = ["ledger", "fern", "atlas"];
    let answers = [
        Some("Nothing from me."),
        Some("Lunch with Sara at 13:00. The rest of the day is free."),
        None,
    ];
    let two = || all(three, answers);
    shot("bot-exchange-5-several", two(), false);
    shot("bot-exchange-5-several-open", two(), true);
    shot(
        "bot-exchange-5-several-before-an-answer",
        all(three, [None, None, None]),
        false,
    );
    shot(
        "bot-exchange-5-several-of-one-colour",
        all(["ledger", "fern", "sol"], answers),
        false,
    );
    let unread = || exchange_with("bm-1", "ledger", vec![failed(question.clone())]);
    let missing = "I can't say yet: Ledger, who knows your monthly limit, isn't running. Mill Lane 12 costs 20 600 kr a month before electricity.";
    shot("bot-exchange-6-no-answer", afford(unread(), missing), false);
    shot(
        "bot-exchange-6-no-answer-open",
        afford(unread(), missing),
        true,
    );
    shot(
        "bot-exchange-7-told-not-started",
        told(failed(signed.clone())),
        false,
    );
    shot(
        "bot-exchange-7-told-not-started-open",
        told(failed(signed)),
        true,
    );
}

/// The page of a bot's routine whose worker has not finished when the next times come.
fn bot_routine_runs(dark: bool) {
    let page = json!({
        "type": "tile", "tile_id": "c", "tile_kind": "module",
        "tile_params": json!({"module": "bots", "screen": "page", "subject": {"bot": "iris"}}).to_string(),
    });
    let run = |id: &str, at: &str, outcome: &str, line: &str| AutomationStateRun {
        id: id.into(),
        at: format!("2026-11-{at}:00+01:00"),
        state: if outcome == "skipped" {
            "skipped"
        } else {
            "delivered"
        }
        .into(),
        outcome: Some(outcome.to_owned()).filter(|is| !["skipped", ""].contains(&&**is)),
        line: Some(line.to_owned()).filter(|line| !line.is_empty()),
        session: (outcome != "skipped").then(|| attn_protocol::SessionID::new("chat-invoices")),
    };
    let invoices = |runs: Vec<AutomationStateRun>| AutomationState {
        id: 1,
        name: "Invoices".into(),
        enabled: true,
        bot: Some("iris".into()),
        when: "Every day at 08:00".into(),
        cron: Some("0 8 * * *".into()),
        prompt: "Have a worker read the new invoices, and tell me of any that is due this week."
            .into(),
        revision: 1,
        session: Some(attn_protocol::SessionID::new("chat-invoices")),
        runs,
        ..AutomationState::default()
    };
    let earlier = [
        run("r2", "10T08:00", "no_reply", ""),
        run(
            "r1",
            "09T08:00",
            "answered",
            "The water bill is due on Friday",
        ),
    ];
    let once = "Skipped: the previous run hadn't finished";
    let thrice = "Skipped 3 times: the previous run hadn't finished";
    let after_one = [
        run("r4", "12T08:00", "skipped", once),
        run("r3", "11T08:00", "", ""),
    ];
    let after_three = [
        run("r7", "12T08:00", "skipped", thrice),
        run("r3", "09T08:00", "", ""),
        run(
            "r1",
            "08T08:00",
            "answered",
            "The water bill is due on Friday",
        ),
    ];
    for (name, runs) in [
        ("bot-routine-skipped", [&after_one[..], &earlier].concat()),
        ("bot-routine-skipped-three", after_three.to_vec()),
    ] {
        let mut state = initial(dark, page.clone(), vec![]);
        state.sessions = Some(vec![
            Session {
                kind: attn_protocol::SessionKind::Chat,
                bot: Some("iris".into()),
                ..session(IRIS_CHAT, "idle")
            },
            Session {
                kind: attn_protocol::SessionKind::Chat,
                routine: Some(1),
                hidden: Some(true),
                ..session("chat-invoices", "idle")
            },
        ]);
        state.bots = Some(vec![Bot {
            id: "iris".into(),
            profile_id: ProfileID::new(PROFILE),
            name: "Iris".into(),
            session_id: attn_protocol::SessionID::new(IRIS_CHAT),
            description: Some("Looks after the house and errands".into()),
            ..Bot::default()
        }]);
        let settings = state.settings.get_or_insert_default();
        for on in ["chat_agents_enabled", "bots_enabled"] {
            settings.insert(on.into(), "true".into());
        }
        let desktops = state.desktops.get_or_insert_default();
        desktops.truncate(1);
        desktops[0].tree_json = page.to_string();
        desktops[0].active_pane_id = "c".into();
        desktops[0].panes.clear();
        let shown = invoices(runs);
        let daemon = scripted().state(state);
        daemon.on("automation_states_get", move |_| {
            message(AutomationStatesMessage {
                profile_id: ProfileID::new(PROFILE),
                automations: vec![shown.clone()],
                ..AutomationStatesMessage::new()
            })
        });
        daemon.on(
            "bot_versions_get",
            |_| json!({"event": "bot_versions", "bot": "iris", "versions": []}),
        );
        let mut world = World::start_sized(daemon, (1100.0, 720.0));
        world.open_desktop();
        world.daemon.emit(built_in_screen(
            "bots",
            "page",
            built_in_files!("bots": "page.luau", "skills.luau", "memory.luau", "worker_list.luau", "worker_pages.luau", "worker.luau", "routines.luau", "when.luau", "diff.luau"),
        ));
        world.settle_until("the page draws", |world| {
            world.screen().find(Target::key("tab.routines")).is_some()
        });
        click(&mut world, Target::key("tab.routines"));
        world.settle_until("the routine is listed", |world| {
            world.screen().find(Target::key("routine.1.open")).is_some()
        });
        snap(&mut world, &format!("{name}-in-list"), dark);
        click(&mut world, Target::key("routine.1.open"));
        snap(&mut world, name, dark);
    }
}

fn home_desktop(dark: bool) {
    let mut world = on_home(home_full_state(dark));
    snap(&mut world, "home-desktop", dark);
}

/// The Home desktop with attn's own screens in its tiles.
fn on_home(mut state: InitialStateMessage) -> World {
    let screen = |module: &str, screen: &str| {
        json!({
            "type": "tile",
            "tile_id": format!("tile-module-{module}-{screen}"),
            "tile_kind": "module",
            "tile_params": json!({ "module": module, "screen": screen }).to_string(),
        })
    };
    let tree = json!({
        "type": "split", "split_id": "home-row", "direction": "vertical", "ratio": 0.5,
        "ratio_mode": "automatic",
        "children": [
            {
                "type": "split", "split_id": "home-first-column", "direction": "horizontal",
                "ratio": 0.25, "children": [screen("about", "attn"), screen("sessions", "home")],
            },
            screen("pull-requests", "pull-requests"),
        ],
    });
    let home = format!("{PROFILE}/home");
    state.desktops.get_or_insert_default().push(Desktop {
        kind: attn_protocol::DesktopKind::Home,
        name: String::new(),
        ..desktop(&home, "0", tree, vec![])
    });
    state.profiles = Some(vec![Profile {
        current_desktop_id: home,
        ..profile()
    }]);
    let mut prefs = rune::prefs::Prefs::memory();
    prefs
        .set(
            attn_app::whats_new::SEEN_PREF,
            &attn_app::whats_new::RELEASE.to_owned(),
        )
        .expect("memory prefs keep every value");
    let mut world = World::start_sized_with_prefs(scripted().state(state), window(), prefs);
    for source in [
        built_in_screen("about", "attn", built_in_files!("about": "attn.luau")),
        built_in_screen(
            "sessions",
            "home",
            built_in_files!("sessions": "home.luau", "home_bands.luau", "rules.luau", "tree.luau"),
        ),
        built_in_screen(
            "pull-requests",
            "pull-requests",
            built_in_files!("pull-requests": "pull-requests.luau"),
        ),
    ] {
        world.daemon.emit(source);
    }
    world.gesture(|app| app.move_to((1.0, 1.0)));
    world
}

const WORKING_AGENT: &str = "\x1b[1m●\x1b[0m Reading native/crates/attn-app/src/desktop/tile_look.rs\r\n  └ Read 412 lines\r\n\r\n\x1b[1m●\x1b[0m The backdrop mixes the tile fill toward the shadow colour, so in light\r\n  mode it lands on a mid gray, darker than every surface around it.\r\n\r\n\x1b[1m●\x1b[0m Update(tile_look.rs)\r\n  └ Updated with 3 additions and 1 removal\r\n\x1b[32m      + fn island_ground(t: &Tokens) -> Color\x1b[0m\r\n\x1b[31m      - const ISLAND_BACKDROP: f32 = 0.3;\x1b[0m\r\n\r\n\x1b[2m* Shooting the tour… (42s · esc to interrupt)\x1b[0m\r\n";

const ASKING_AGENT: &str = "\x1b[1m●\x1b[0m Three tests changed; all pass on Linux.\r\n\r\n  Land the hairline look now?\r\n\r\n  \x1b[36m> 1. Yes, land it\x1b[0m\r\n    2. Show me another\r\n";

fn desktop_islands(dark: bool) {
    for (active, name) in [("a", "desktop-islands"), ("m", "desktop-islands-document")] {
        let mut state = tended_agent(dark);
        state.sessions.get_or_insert_default().push(Session {
            label: "reviewer".into(),
            ..session("sb", "waiting_input")
        });
        let d = &mut state.desktops.as_mut().expect("desktops")[0];
        d.tree_json = row(vec![
            pane("a"),
            below(pane("b"), document_tile("m", "/repo/plan.md")),
        ])
        .to_string();
        d.panes.push(agent_pane(DESKTOP, "b", "sb"));
        d.active_pane_id = active.into();
        let mut prefs = rune::prefs::Prefs::memory();
        prefs
            .set("attn.workspace.tileLook", &"islands".to_owned())
            .expect("memory prefs keep every value");
        prefs
            .set(
                attn_app::whats_new::SEEN_PREF,
                &attn_app::whats_new::RELEASE.to_owned(),
            )
            .expect("memory prefs keep every value");
        let mut world = World::start_sized_with_prefs(scripted().state(state), window(), prefs);
        world.open_desktop();
        deliver(&mut world, "/repo/plan.md", DOCUMENT, None);
        write_to(&mut world, "r-a", WORKING_AGENT);
        write_to(&mut world, "r-b", ASKING_AGENT);
        world.gesture(|app| app.move_to((1.0, 1.0)));
        snap(&mut world, name, dark);
    }
}

const REMOTE_SHELL: &str = "\x1b[32mvictor@ai-sandbox\x1b[0m:\x1b[34m/data\x1b[0m$ wc -l cities.csv\r\n150001 cities.csv\r\n\x1b[32mvictor@ai-sandbox\x1b[0m:\x1b[34m/data\x1b[0m$ attn open cities.csv\r\nopened /data/cities.csv\r\n\x1b[32mvictor@ai-sandbox\x1b[0m:\x1b[34m/data\x1b[0m$ ";

const CITIES: &str = r#"
local ui = require("@rune/ui")
local names = { "Misurrika", "Surloraloda", "Raka", "Lonono", "Hamvobelnobel", "Vostadbeltenno", "Hamda" }
return { render = function()
	local rows = {}
	for i, city in names do
		table.insert(rows, ui.row({ key = city, gap = 24, px = 12, py = 5 }, {
			ui.text(tostring(i), { size = 12, color = "text-2" }),
			ui.text(city, { size = 12 }),
		}))
	end
	return ui.col({ grow = 1, py = 8 }, rows)
end }
"#;

/// A shell and a module's screen for a file of one machine, once the link to it is lost or silent.
fn tiles_of_a_lost_machine(dark: bool) {
    let link = |state: &str, reach: &str| {
        vec![OutpostInfo {
            id: "sandbox".into(),
            name: "ai-sandbox".into(),
            state: attn_protocol::OutpostState::from_wire(state),
            reach: attn_protocol::OutpostReach::from_wire(reach),
            ..OutpostInfo::default()
        }]
    };
    for (active, name, state_now, reach_now) in [
        ("a", "lost-machine", "lost", "unreachable"),
        ("m", "lost-machine-module", "lost", "unreachable"),
        ("a", "silent-machine", "stalled", "reachable"),
    ] {
        let subject = json!({"attn": "file", "machine": "sandbox", "path": "/data/cities.csv"});
        let tile = json!({"type": "tile", "tile_id": "m", "tile_kind": "module", "tile_params":
            json!({"module": "cities", "screen": "cities", "subject": subject}).to_string()});
        let mut state = initial(dark, tile, vec![]);
        let shell = &mut state.sessions.as_mut().expect("sessions")[0];
        shell.host = Some("sandbox".into());
        shell.agent = "shell".into();
        shell.label = "data".into();
        state.outposts = Some(link("connected", "reachable"));
        state.desktops.as_mut().expect("desktops")[0].active_pane_id = active.into();
        let mut world = start(scripted().state(state));
        world.open_desktop();
        world.daemon.emit(ModuleSourceEvent {
            built_in: None,
            files: BTreeMap::from([("cities.luau".to_owned(), CITIES.to_owned())]),
            ..built_in_screen("cities", "cities", BTreeMap::new())
        });
        world.daemon.emit(attn_protocol::ModuleProgramsEvent {
            module: "cities".into(),
            profile_id: ProfileID::new(PROFILE),
            programs: vec![attn_protocol::ModuleScreenProgram {
                program: "cities".into(),
                state: attn_protocol::ModuleProgramStatus::Started,
            }],
            ..attn_protocol::ModuleProgramsEvent::new()
        });
        write_to(&mut world, "r-a", REMOTE_SHELL);
        world.daemon.emit(attn_protocol::OutpostsUpdatedMessage {
            outposts: link(state_now, reach_now),
            ..attn_protocol::OutpostsUpdatedMessage::new()
        });
        world.settle();
        world.gesture(|app| app.move_to((1.0, 1.0)));
        snap(&mut world, name, dark);
    }
}

fn home_whats_new(dark: bool) {
    let mut state = initial(dark, document_tile("m", "/repo/plan.md"), vec![]);
    state.crew = Some(crew());
    let mut prefs = rune::prefs::Prefs::memory();
    prefs
        .set(
            attn_app::whats_new::SEEN_PREF,
            &attn_app::whats_new::RELEASE.to_owned(),
        )
        .expect("memory prefs keep every value");
    let mut world = World::start_sized_with_prefs(scripted().state(state), window(), prefs);
    press(&mut world, Action::SessionGoToDashboard);
    snap(&mut world, "home-whats-new", dark);
}

fn manage_crew(dark: bool, member: &str, tab: &str, name: &str) {
    let mut world = crew_page(dark);
    click(&mut world, Target::key(format!("crew.roster.{member}")));
    click(&mut world, Target::key(format!("crew.tab.{tab}")));
    snap(&mut world, name, dark);
}

fn crew_page(dark: bool) -> World {
    crew_page_with(dark, false)
}

fn crew_smallest(dark: bool) {
    let mut world = crew_page_with(dark, true);
    snap(&mut world, "crew-smallest", dark);
    click(&mut world, Target::key("crew.rename"));
    snap(&mut world, "crew-renaming", dark);
}

fn crew_page_with(dark: bool, smallest: bool) -> World {
    let mut state = initial(dark, document_tile("m", "/repo/plan.md"), vec![]);
    if smallest && let Some(settings) = state.settings.as_mut() {
        settings.insert("uiScale".into(), "1.5".into());
    }
    state.crew = Some(
        crew()
            .into_iter()
            .map(|m| CrewMember {
                resolved_model: Some("fable".into()),
                ..m
            })
            .collect(),
    );
    if let Some(settings) = state.settings.as_mut() {
        settings.insert("default_terminal_model_claude".into(), "fable".into());
    }
    let daemon = scripted().state(state);
    daemon.set_harnesses(attn_testkit::built_in_harnesses());
    daemon
        .on("crew_charter_get", |r: &Request| {
            message(CrewCharterGetResultMessage {
                success: true,
                member: r["member"].as_str().map(Into::into),
                charter: Some(CrewCharterDocument {
                    content: String::new(),
                    token: "t1".into(),
                }),
                ..CrewCharterGetResultMessage::new()
            })
        })
        .on("crew_handoffs_get", |r: &Request| {
            message(CrewHandoffsGetResultMessage {
                success: true,
                member: r["member"].as_str().map(Into::into),
                ..CrewHandoffsGetResultMessage::new()
            })
        })
        .on("launch_desktop_get", |r: &Request| {
            message(LaunchDesktopResultMessage {
                request_id: request_id(r),
                action: "launch_desktop_get".into(),
                success: true,
                desktops: Some(vec![Desktop {
                    id: DESKTOP.into(),
                    profile_id: ProfileID::new(PROFILE),
                    name: "Work".into(),
                    shortcut_slot: Some(1),
                    ..Desktop::default()
                }]),
                ..LaunchDesktopResultMessage::new()
            })
        });
    picker_models(&daemon);
    let mut world = start(daemon);
    if smallest {
        world.resize((800.0, 600.0));
    }
    run(&mut world, Action::OpenCrew);
    world
}

fn desktop_naming(dark: bool) {
    let mut world = crew_page(dark);
    click(&mut world, Target::key("crew.tab.launch"));
    world
        .automate(
            "press",
            json!({"target": {"key": "crew.launch.chief.desktop-trigger"}}),
        )
        .expect("the Desktop list opens");
    world
        .automate(
            "press",
            json!({"target": {"role": "list-box-option", "name": "A new desktop…"}}),
        )
        .expect("the Desktop list offers a new desktop");
    snap(&mut world, "desktop-naming", dark);
}

fn palette_chief(dark: bool) {
    let mut world = with_crew(dark);
    press(&mut world, Action::UiCommandPalette);
    snap(&mut world, "palette-chief", dark);
}

fn notifications(dark: bool) {
    let mut world = with_document(dark);
    click(&mut world, Target::key("titlebar.notifications"));
    snap(&mut world, "notifications", dark);
}

/// A machine's cleanup warning over the worktrees that its cleanup is about to delete. Keeping one is remembered.
fn cleanup_warning(
    dark: bool,
    leaving: usize,
    outpost: Option<(&str, &str)>,
    due_in_days: i64,
) -> World {
    const WORK: [(&str, &str, i64); 30] = [
        ("attn", "fix-login-redirect", 21),
        ("attn", "faster-search", 19),
        ("oven", "preview-logs", 18),
        ("nisse", "calendar-sync", 16),
        ("shell-config", "fish-prompt", 15),
        ("attn", "release-notes", 14),
        ("oven", "postgres-upgrade", 14),
        ("attn", "sidebar-icons", 13),
        ("nisse", "reminder-sounds", 13),
        ("attn", "tidy-shortcuts", 12),
        ("attn", "quieter-bell", 12),
        ("oven", "cron-times", 12),
        ("blood", "better-errors", 12),
        ("attn", "copy-as-markdown", 11),
        ("attn", "paste-images", 11),
        ("nisse", "week-view", 11),
        ("oven", "alias-check", 11),
        ("attn", "diff-colors", 10),
        ("blood", "faster-lexer", 10),
        ("attn", "drag-tabs", 10),
        ("shell-config", "git-aliases", 10),
        ("attn", "queue-order", 9),
        ("oven", "log-search", 9),
        ("attn", "font-sizes", 9),
        ("nisse", "family-colors", 9),
        ("attn", "link-previews", 9),
        ("blood", "store-cleanup", 8),
        ("attn", "empty-states", 8),
        ("oven", "backup-names", 8),
        ("attn", "menu-icons", 8),
    ];
    const DAY: i64 = 24 * 60;
    let worktree = |repo: &str, name: &str, idle: i64| Worktree {
        path: format!("/home/me/projects/{repo}--{name}"),
        branch: name.into(),
        main_repo: format!("/home/me/projects/{repo}"),
        observed_at: Some(minutes_ago(20)),
        last_activity_at: Some(minutes_ago(idle * DAY)),
        ..Worktree::default()
    };
    let due_at = minutes_ago(-due_in_days * DAY);
    let mut held: Vec<Worktree> = WORK[..leaving]
        .iter()
        .map(|(repo, name, idle)| Worktree {
            sweep_status: Some("leaving".into()),
            sweep_at: Some(due_at.clone()),
            next_check_at: Some(due_at.clone()),
            ..worktree(repo, name, *idle)
        })
        .collect();
    held.push(Worktree {
        sweep_status: Some("scheduled".into()),
        sweep_reason: Some("idle 3 of 7 days".into()),
        sweep_at: Some(minutes_ago(-4 * DAY)),
        ..worktree("attn", "voice-notes", 3)
    });
    held.push(Worktree {
        pinned: Some(true),
        sweep_status: Some("pinned".into()),
        sweep_reason: Some("kept forever by you".into()),
        ..worktree("oven", "worker-spike", 30)
    });
    let held = std::sync::Arc::new(std::sync::Mutex::new(held));

    let machine = outpost.map_or("home-machine", |(name, _)| name);
    let warning = Notification {
        id: format!("worktree_sweep_start:{machine}"),
        kind: "worktree_sweep_start".into(),
        severity: attn_protocol::NotificationSeverity::Warning,
        title: format!(
            "Worktree cleanup on {}",
            outpost.map_or("home", |(name, _)| name)
        ),
        source_kind: "machine".into(),
        source_id: machine.into(),
        created_at: minutes_ago(12),
        actions: Some(vec![attn_protocol::NotificationAction {
            kind: "list_leaving_worktrees".into(),
            label: "Show worktrees".into(),
            target_id: machine.into(),
            due_at: Some(due_at),
        }]),
        ..Notification::default()
    };

    let mut state = initial(dark, document_tile("m", "/repo/plan.md"), vec![]);
    state.home_name = Some("home".into());
    let work = [
        "Search",
        "Login",
        "Release notes",
        "Backups",
        "Icons",
        "Docs",
        "Calendar",
        "Colors",
    ];
    for (session, label) in state.sessions.iter_mut().flatten().zip(work) {
        session.label = label.into();
    }
    state.outposts = outpost.map(|(name, reached)| {
        vec![attn_protocol::OutpostInfo {
            id: name.into(),
            name: name.into(),
            destination: format!("{name}:22"),
            state: attn_protocol::OutpostState::from_wire(reached),
            reach: attn_protocol::OutpostReach::Reachable,
            state_since: minutes_ago(DAY),
            ..Default::default()
        }]
    });
    let daemon = scripted().state(state);
    daemon.on("notification_list", move |r: &Request| {
        message(NotificationListResultMessage {
            request_id: r["request_id"].as_str().unwrap_or_default().into(),
            success: true,
            notifications: Some(vec![warning.clone()]),
            unread_count: 1,
            ..NotificationListResultMessage::new()
        })
    });
    daemon.on("notification_mark_read", |_: &Request| ());
    daemon.on("session_list", |r: &Request| {
        message(SessionListResultMessage {
            request_id: r["request_id"].as_str().unwrap().into(),
            success: true,
            result: Some(SessionListResult::default()),
            ..SessionListResultMessage::new()
        })
    });
    let listed = held.clone();
    let lost = outpost.is_some_and(|(_, reached)| reached != "connected");
    daemon.on("worktree_list", move |r: &Request| {
        message(WorktreeListResultEvent {
            request_id: r["request_id"].as_str().map(str::to_owned),
            success: !lost,
            worktree_list_result: WorktreeListResult {
                worktrees: listed.lock().unwrap().clone(),
                ..WorktreeListResult::default()
            },
            ..WorktreeListResultEvent::new()
        })
    });
    daemon.on("worktree_keep", move |r: &Request| {
        let keep = r["keep"].as_bool().unwrap();
        let mut held = held.lock().unwrap();
        let mut worktrees = held.iter_mut();
        let kept = worktrees
            .find(|w| w.path == r["path"].as_str().unwrap())
            .unwrap();
        kept.pinned = Some(keep);
        kept.sweep_status = Some(if keep { "pinned" } else { "leaving" }.into());
        message(attn_protocol::WorktreeKeepResultEvent {
            request_id: r["request_id"].as_str().map(str::to_owned),
            success: true,
            worktrees: Some(vec![kept.clone()]),
            ..attn_protocol::WorktreeKeepResultEvent::new()
        })
    });
    let mut world = start(daemon);
    click(&mut world, Target::key("titlebar.notifications"));
    click(
        &mut world,
        Target::key(format!("notifications.row.worktree_sweep_start:{machine}")),
    );
    world
}

fn cleanup_warnings(dark: bool) {
    let row = |machine: &str| format!("notifications.row.worktree_sweep_start:{machine}");
    let key = |part: &str| Target::key(format!("{}.{part}", row("home-machine")));
    let draw = |name: &str, leaving, outpost, due_in_days, pressed: Option<Target>| {
        let mut world = cleanup_warning(dark, leaving, outpost, due_in_days);
        if let Some(target) = pressed {
            click(&mut world, target);
        }
        snap(&mut world, &format!("cleanup-warning-{name}"), dark);
    };
    let search = "leaving./home/me/projects/attn--faster-search";
    let on_oma = Target::key(format!("{}.{search}", row("oma")));
    let oma = Some(("oma", "connected"));
    draw("1", 1, None, 3, None);
    draw("3", 3, None, 3, None);
    draw("30", 30, None, 3, None);
    draw("kept", 30, None, 3, Some(key("keep-all")));
    draw("begun", 3, None, -1, None);
    draw("other-machine", 3, oma, 3, None);
    draw("unreachable", 3, Some(("oma", "lost")), 3, None);
    draw("ledger-one", 3, None, 3, Some(key(search)));
    draw("ledger-all", 30, None, 3, Some(key("show-all")));
    draw("ledger-other-machine", 3, oma, 3, Some(on_oma));
}

fn session_menu(dark: bool) {
    let mut world = with_document(dark);
    click(&mut world, Target::key("sidebar.session.s0.actions"));
    snap(&mut world, "session-menu", dark);
}

fn queue_flow(dark: bool) -> World {
    let mut state = initial(dark, document_tile("m", "/repo/plan.md"), vec![]);
    state.crew = Some(crew());
    if let Some(settings) = state.settings.as_mut() {
        settings.insert("queue_mode_enabled".to_owned(), "true".to_owned());
    }
    let mut world = World::start_sized(scripted().state(state), window());
    press(&mut world, Action::SessionGoToDashboard);
    world
}

fn queue_home(dark: bool) {
    let mut world = queue_flow(dark);
    snap(&mut world, "queue-home", dark);
}

fn queue_agent_list(dark: bool) {
    let mut world = queue_flow(dark);
    click(&mut world, Target::key("queue.agents-toggle"));
    snap(&mut world, "queue-agent-list", dark);
}

fn queue_seeded(dark: bool, home: bool, sidebar_hidden: bool, slots: usize) -> World {
    queue_seeded_and(dark, home, sidebar_hidden, slots, |_| {})
}

fn queue_seeded_and(
    dark: bool,
    home: bool,
    sidebar_hidden: bool,
    slots: usize,
    answers: impl FnOnce(&Daemon),
) -> World {
    let mut state = initial(dark, document_tile("m", "/repo/plan.md"), vec![]);
    state.crew = Some(crew());
    if let Some(settings) = state.settings.as_mut() {
        settings.insert("queue_mode_enabled".to_owned(), "true".to_owned());
    }
    let desktops = state.desktops.get_or_insert_default();
    for n in desktops.len()..slots {
        let id = format!("work/desktop_{}", n + 1);
        let mut empty = desktop(&id, &format!("9{n}"), Value::Null, vec![]);
        empty.tree_json = String::new();
        empty.name = format!("Desktop {}", n + 1);
        desktops.push(empty);
    }
    for (n, desktop) in desktops.iter_mut().enumerate() {
        desktop.shortcut_slot = (n < slots).then_some(n as i64 + 1);
    }
    for (session, opened) in state
        .sessions
        .iter_mut()
        .flatten()
        .zip(["2026-11-12T08:55:00Z", "2026-11-12T07:00:00Z"])
    {
        session.state = attn_protocol::SessionState::WaitingInput;
        session.turn_owed = Some(true);
        session.turn_opened_at = Some(opened.into());
    }
    state.asks = Some(vec![Ask {
        id: "a-cache".into(),
        session_id: attn_protocol::SessionID::new("s0"),
        subject: "Cache store".into(),
        base_dir: "/repo".into(),
        created_at: "2026-11-17T09:00:00Z".into(),
        ..Ask::default()
    }]);
    let daemon = scripted().state(state);
    answers(&daemon);
    let mut world = World::start_sized(daemon, window());
    press(&mut world, Action::SessionGoToDashboard);
    if !home {
        click(&mut world, Target::key("queue.desktop.1"));
        world.gesture(|app| app.move_to((1100.0, 700.0)));
    }
    if sidebar_hidden {
        click(&mut world, Target::key("titlebar.sidebar"));
        world.gesture(|app| app.move_to((1100.0, 700.0)));
    }
    world
}

fn queue_seeded_home(dark: bool) {
    let mut world = queue_seeded(dark, true, false, 3);
    snap(&mut world, "queue-seeded-home", dark);
}

fn queue_runs(dark: bool, open: bool, name: &str) {
    if !drawing(name) {
        return;
    }
    let mut state = initial(dark, document_tile("m", "/repo/plan.md"), vec![]);
    let mut members = crew();
    members[0].agent = Some("claude".into());
    members[0].model = Some("opus".into());
    state.crew = Some(members);
    if let Some(settings) = state.settings.as_mut() {
        settings.insert("queue_mode_enabled".to_owned(), "true".to_owned());
    }
    for (session, (run_id, opened)) in state.sessions.iter_mut().flatten().zip([
        ("r1", "2026-11-12T08:55:00Z"),
        ("r2", "2026-11-12T07:00:00Z"),
    ]) {
        session.state = attn_protocol::SessionState::WaitingInput;
        session.turn_owed = Some(true);
        session.turn_opened_at = Some(opened.into());
        session.automations_queue = Some(true);
        session.automation = Some(AutomationProvenance {
            definition_id: 1,
            definition_name: "Morning digest".into(),
            run_id: run_id.into(),
            trigger_type: "scheduled".into(),
            ..AutomationProvenance::default()
        });
    }
    let mut world = World::start_sized(scripted().state(state), window());
    press(&mut world, Action::SessionGoToDashboard);
    if open {
        world.gesture(|app| {
            let run = app.runtime.find("queue-run.s1").expect("the run is listed");
            app.move_to(run);
        });
    }
    snap(&mut world, name, dark);
}

fn queue_seeded_agent(dark: bool) {
    let mut world = queue_seeded(dark, false, false, 3);
    snap(&mut world, "queue-seeded-agent", dark);
}

fn queue_bar_runs_peek(dark: bool) {
    let mut state = initial(dark, document_tile("m", "/repo/plan.md"), vec![]);
    if let Some(settings) = state.settings.as_mut() {
        settings.insert("queue_mode_enabled".to_owned(), "true".to_owned());
    }
    for session in state.sessions.iter_mut().flatten().take(1) {
        session.state = attn_protocol::SessionState::WaitingInput;
        session.turn_owed = Some(true);
        session.turn_opened_at = Some("2026-11-12T08:55:00Z".into());
        session.automation = Some(AutomationProvenance {
            definition_id: 1,
            definition_name: "Nightly verify that deployment artifacts match the signed manifests and publish the staging release report".into(),
            run_id: "r1".into(),
            trigger_type: "scheduled".into(),
            ..AutomationProvenance::default()
        });
    }
    let mut world = World::start_sized(scripted().state(state), window());
    click(&mut world, Target::role("button").name("Collapse sidebar"));
    world.gesture(|app| {
        if let Some(chip) = app.runtime.find("queue-bar.runs") {
            app.move_to(chip);
        }
    });
    snap(&mut world, "queue-bar-runs-peek", dark);
}

fn queue_bar(dark: bool) {
    let mut world = queue_seeded(dark, false, true, 3);
    snap(&mut world, "queue-bar", dark);
}

fn queue_bar_peek(dark: bool) {
    let mut world = queue_seeded(dark, false, true, 3);
    world.gesture(|app| {
        let pill = app
            .runtime
            .find("queue-bar.pill")
            .expect("the bar shows its pill");
        app.move_to(pill);
    });
    assert!(
        world.screen().find(Target::key("queue-bar.peek")).is_some(),
        "the peek opens"
    );
    snap(&mut world, "queue-bar-peek", dark);
}

/// The home's order of `ids`, where one that starts with "a-" is an ask's.
fn home_order(ids: &[&str]) -> attn_protocol::QueueOrder {
    let count = ids.len() as i64;
    let place = |(at, id): (usize, &&str)| attn_protocol::QueuePlace {
        ask_id: id.starts_with("a-").then(|| (*id).to_owned()),
        session_id: (!id.starts_with("a-")).then(|| attn_protocol::SessionID::new(*id)),
        next: (count > 1).then_some((at as i64 + 1) % count),
    };
    attn_protocol::QueueOrder {
        revision: 1,
        places: ids.iter().enumerate().map(place).collect(),
    }
}

/// A stopped agent, a working one with an open ask, and an ask whose agent closed.
fn queue_v2(dark: bool, module: bool) {
    let mut state = initial(dark, document_tile("m", "/repo/plan.md"), vec![]);
    let settings = state.settings.get_or_insert_default();
    settings.insert("queue_mode_enabled".into(), "true".into());
    settings.insert("queue_v2_enabled".into(), "true".into());
    if module {
        settings.insert("sidebar.screen".into(), "sessions/sessions".into());
    }
    let asked = |id: &str, session: &str, subject: &str, at: &str| Ask {
        id: id.into(),
        session_id: attn_protocol::SessionID::new(session),
        subject: subject.into(),
        base_dir: "/repo".into(),
        created_at: at.into(),
        ..Ask::default()
    };
    state.queue_order = Some(home_order(&["s1", "s0", "a-cache"]));
    let (ask_at, left_at) = ("2026-11-12T07:30:00Z", "2026-11-12T08:55:00Z");
    state.asks = Some(vec![
        asked("a-release", "s0", "Ship the release?", ask_at),
        Ask {
            seed_id: Some("s-builds".into()),
            seed_title: Some("Faster builds".into()),
            ..asked("a-cache", "gone", "Move the build cache?", left_at)
        },
    ]);
    let sessions = state.sessions.get_or_insert_default();
    sessions[0].state = attn_protocol::SessionState::Working;
    sessions[0].needs_you = Some(attn_protocol::NeedsYou {
        since: ask_at.into(),
        asks: Some(vec!["a-release".into()]),
    });
    sessions[1].state = attn_protocol::SessionState::WaitingInput;
    sessions[1].turn_owed = Some(true);
    sessions[1].turn_opened_at = Some("2026-11-12T07:00:00Z".into());
    let mut world = World::start_sized(scripted().state(state), window());
    if module {
        let mut sessions = built_in_screen(
            "sessions",
            "sessions",
            built_in_files!("sessions": "sessions.luau", "rules.luau", "desktops.luau", "groups.luau", "row.luau", "tree.luau"),
        );
        sessions.screens[0].place = attn_protocol::ModulePlace::Sidebar;
        world.daemon.emit(sessions);
        world.settle_until("the module lists the ask", |world| {
            (world.screen())
                .find(Target::role("list-item").name("Open Move the build cache?"))
                .is_some()
        });
        return snap(&mut world, "queue-v2-module", dark);
    }
    press(&mut world, Action::SessionGoToDashboard);
    snap(&mut world, "queue-v2", dark);
    click(&mut world, Target::key("titlebar.sidebar"));
    world.gesture(|app| {
        let pill = (app.runtime.find("queue-bar.pill")).expect("the bar shows its pill");
        app.move_to(pill);
    });
    snap(&mut world, "queue-v2-peek", dark);
}

/// Agents that wait under those that started them: some at rest, one closed, one the Chief's.
fn queue_family_state(dark: bool, folded: bool, deep: usize) -> InitialStateMessage {
    use attn_protocol::{
        ActorView, BuiltinDelegationRole as Role, ClosedDispatcher, SessionDelegationRole,
        SessionLedgerEntry,
    };
    let mut state = initial(dark, document_tile("m", "/repo/plan.md"), vec![]);
    let settings = state.settings.get_or_insert_default();
    for (key, on) in [
        ("queue_mode_enabled", true),
        ("queue_v2_enabled", true),
        ("queue.fold", folded),
    ] {
        settings.insert(key.into(), on.to_string());
    }
    let role = |name: &str, builtin| {
        Some(SessionDelegationRole {
            name: name.into(),
            builtin: Some(builtin),
            ..SessionDelegationRole::default()
        })
    };
    let orchestrator = || role("Orchestrator", Role::Orchestrator);
    let builder = || role("Builder", Role::Builder);
    let pathfinder = || role("Pathfinder", Role::Pathfinder);
    let agent = |id: &str, name: &str, by: &str, role, minute: Option<u32>, state: &str| Session {
        label: name.into(),
        delegation_role: role,
        dispatcher_session_id: (!by.is_empty()).then(|| attn_protocol::SessionID::new(by)),
        turn_owed: minute.map(|_| true),
        turn_opened_at: minute.map(|minute| format!("2026-11-12T07:{minute:02}:00Z")),
        ..session(id, state)
    };
    let waits = "waiting_input";
    let closed = ClosedDispatcher {
        entry: SessionLedgerEntry {
            id: attn_protocol::SessionID::new("f-plan"),
            label: "Spring release".into(),
            agent: "claude".into(),
            directory: "/repo".into(),
            profile_id: ProfileID::new(PROFILE),
            closed_at: Some("2026-11-12T06:00:00Z".into()),
            ..SessionLedgerEntry::default()
        },
        delegation_role: pathfinder(),
        dispatcher_session_id: Some(attn_protocol::SessionID::new("f-chief")),
        dispatcher: Some(ActorView {
            name: "Chief".into(),
            r#ref: attn_protocol::ActorRef::new("session:f-chief"),
        }),
    };
    let mut sessions = vec![
        Session {
            chief_of_staff: Some(true),
            crew_member: Some("chief".into()),
            ..agent("f-chief", "Chief", "", None, None, "working")
        },
        Session {
            closed_dispatchers: Some(vec![closed]),
            ..agent(
                "f-lead",
                "Spring release",
                "f-plan",
                orchestrator(),
                Some(1),
                "pending_approval",
            )
        },
        agent(
            "f-pay",
            "Payments and their refunds",
            "f-lead",
            orchestrator(),
            None,
            "idle",
        ),
        agent(
            "f-mail",
            "Refunds: new email",
            "f-pay",
            builder(),
            Some(2),
            waits,
        ),
        Session {
            turn_snoozed_until: Some("2026-11-13T09:00:00Z".into()),
            ..agent(
                "f-search",
                "Search and its index",
                "f-lead",
                orchestrator(),
                Some(3),
                waits,
            )
        },
        agent(
            "f-night",
            "Index every night",
            "f-search",
            builder(),
            Some(4),
            waits,
        ),
        agent(
            "f-price",
            "Import the price list",
            "",
            pathfinder(),
            Some(5),
            waits,
        ),
        agent("f-check", "checkout tests", "", None, Some(6), "idle"),
        agent("f-theme", "Theme colors", "", pathfinder(), None, "working"),
    ];
    let mut order = vec!["f-lead", "f-mail", "f-night", "f-price", "f-check"]
        .into_iter()
        .map(str::to_owned)
        .collect::<Vec<_>>();
    let mut above = "f-night".to_owned();
    for level in 0..deep {
        let id = format!("f-deep-{level}");
        let name = format!("Level {} of the index", level + 4);
        let last = level + 1 == deep;
        let minute = last.then_some(7);
        sessions.push(agent(
            &id,
            &name,
            &above,
            builder(),
            minute,
            if last { waits } else { "idle" },
        ));
        if last {
            order.push(id.clone());
        }
        above = id;
    }
    let order: Vec<&str> = order.iter().map(String::as_str).collect();
    state.queue_order = Some(home_order(&order));
    state.desktops = Some(
        (sessions.iter().enumerate())
            .map(|(n, session)| {
                let (id, pane_id) = (format!("work/desktop_{n}"), format!("p{n}"));
                let panes = vec![agent_pane(&id, &pane_id, session.id.as_str())];
                desktop(&id, &(n + 1).to_string(), pane(&pane_id), panes)
            })
            .collect(),
    );
    state.sessions = Some(sessions);
    state
}

fn queue_family(dark: bool) {
    for (folded, deep, name) in [
        (false, 0, "queue-family-expand"),
        (true, 0, "queue-family-fold"),
        (false, 9, "queue-family-deep"),
    ] {
        let state = queue_family_state(dark, folded, deep);
        let mut world = World::start_sized(scripted().state(state), window());
        press(&mut world, Action::SessionGoToDashboard);
        snap(&mut world, name, dark);
    }
}

/// An agent of a queue: its id, its name, its role, the id of the one that started it, and its
/// state, which is "closed", "snoozed", "asks" for one at work with an open ask, or a session's. One
/// that waits also has the minute since when.
type Queued = (
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    Option<u32>,
);

/// Queues whose agents at rest make runs, by what each shows.
const QUEUE_TREES: [(&str, &[Queued]); 7] = [
    (
        "closed-run",
        &[
            (
                "r-disk",
                "Agents on one computer",
                "",
                "",
                "waiting_input",
                Some(57),
            ),
            (
                "r-mem",
                "Memory limits per agent on lab-box",
                "Pathfinder",
                "r-disk",
                "waiting_input",
                Some(55),
            ),
            ("r-first", "Shared agents", "", "", "closed", None),
            (
                "r-ways",
                "Compare the ways to share",
                "Pathfinder",
                "r-first",
                "closed",
                None,
            ),
            (
                "r-plan",
                "Plan of the home contract",
                "Pathfinder",
                "r-ways",
                "closed",
                None,
            ),
            (
                "r-build",
                "Build shared agents across two homes",
                "Orchestrator",
                "r-plan",
                "snoozed",
                None,
            ),
            (
                "r-test",
                "Home contract for shared agents",
                "Builder",
                "r-build",
                "idle",
                Some(59),
            ),
        ],
    ),
    (
        "siblings",
        &[
            (
                "r-roll",
                "Queue rollout",
                "Orchestrator",
                "",
                "working",
                None,
            ),
            (
                "r-tile",
                "Asks in the tile",
                "Builder",
                "r-roll",
                "pending_approval",
                Some(46),
            ),
            (
                "r-settle",
                "Settle on the phone",
                "Builder",
                "r-roll",
                "asks",
                Some(51),
            ),
            (
                "r-bar",
                "Title bar without a number",
                "Builder",
                "r-roll",
                "waiting_input",
                Some(54),
            ),
            (
                "r-guide",
                "Guide page for the queue",
                "Builder",
                "r-roll",
                "idle",
                Some(59),
            ),
        ],
    ),
    (
        "parent",
        &[
            (
                "r-prep",
                "Release prep",
                "Orchestrator",
                "",
                "waiting_input",
                Some(56),
            ),
            (
                "r-crash",
                "Crash probe",
                "Builder",
                "r-prep",
                "pending_approval",
                Some(49),
            ),
            (
                "r-chat",
                "Review chat recovery",
                "Pathfinder",
                "r-prep",
                "working",
                None,
            ),
            (
                "r-replay",
                "Replay checker",
                "Builder",
                "r-chat",
                "idle",
                Some(58),
            ),
            ("r-import", "Notebook import", "", "", "idle", Some(59)),
        ],
    ),
    (
        "deep",
        &[
            (
                "r-found",
                "Foundation",
                "Pathfinder",
                "",
                "waiting_input",
                Some(38),
            ),
            (
                "r-server",
                "Server per profile",
                "Orchestrator",
                "r-found",
                "closed",
                None,
            ),
            (
                "r-prune",
                "Retention and pruning",
                "Builder",
                "r-server",
                "pending_approval",
                Some(48),
            ),
            (
                "r-study",
                "Vacuum study",
                "Pathfinder",
                "r-prune",
                "working",
                None,
            ),
            (
                "r-wal",
                "Measure the log's growth",
                "Builder",
                "r-study",
                "waiting_input",
                Some(52),
            ),
        ],
    ),
    (
        "fork",
        &[
            ("r-shop", "Open the new shop", "", "", "closed", None),
            (
                "r-open",
                "Prepare the opening",
                "Orchestrator",
                "r-shop",
                "working",
                None,
            ),
            (
                "r-signs",
                "Write the shop signs",
                "Pathfinder",
                "r-open",
                "closed",
                None,
            ),
            (
                "r-paint",
                "Paint the shop signs",
                "Orchestrator",
                "r-signs",
                "snoozed",
                None,
            ),
            (
                "r-brush",
                "Order the brushes",
                "Builder",
                "r-paint",
                "waiting_input",
                Some(50),
            ),
            (
                "r-flyer",
                "Print the flyers",
                "Builder",
                "r-open",
                "idle",
                Some(58),
            ),
        ],
    ),
    (
        "long",
        &[
            (
                "r-why",
                "Find out why the Linux runner loses its connection to the home after the machine wakes up",
                "Pathfinder",
                "",
                "working",
                None,
            ),
            (
                "r-link",
                "Reconnect the outpost link when the laptop changes networks in the middle of a long upload",
                "Builder",
                "r-why",
                "pending_approval",
                Some(29),
            ),
            (
                "r-proof",
                "Write the regression test that reproduces what the user saw with two homes paired to one phone",
                "Builder",
                "r-why",
                "asks",
                Some(42),
            ),
            (
                "r-retry",
                "Retry-with-backoff-in-network-and-outposts",
                "",
                "",
                "waiting_input",
                Some(58),
            ),
        ],
    ),
    (
        "kinds",
        &[
            ("r-crew", "Chief", "", "", "chief", None),
            (
                "r-crash",
                "Crash recovery",
                "Orchestrator",
                "",
                "working",
                None,
            ),
            (
                "r-needs",
                "Needs an approval",
                "Builder",
                "r-crash",
                "pending_approval",
                Some(44),
            ),
            (
                "r-asked",
                "Asked a question in chat",
                "",
                "",
                "waiting_input",
                Some(48),
            ),
            ("r-lens", "Lens", "Orchestrator", "", "working", None),
            (
                "r-works",
                "Works on, with an open ask",
                "Builder",
                "r-lens",
                "asks",
                Some(52),
            ),
            (
                "a-name",
                "Which name for the new tile?",
                "",
                "",
                "ask",
                Some(55),
            ),
            (
                "r-chief",
                "Order the labels",
                "Builder",
                "r-crew",
                "idle",
                Some(58),
            ),
            ("r-done", "Finished its turn", "", "", "idle", Some(59)),
        ],
    ),
];

/// A home whose queue holds `agents`, in the order since when they wait.
fn queue_tree_state(dark: bool, agents: &[Queued]) -> InitialStateMessage {
    use attn_protocol::{
        BuiltinDelegationRole as Role, ClosedDispatcher, NeedsYou, SessionDelegationRole,
        SessionID, SessionLedgerEntry,
    };
    let mut state = initial(dark, document_tile("m", "/repo/plan.md"), vec![]);
    let settings = state.settings.get_or_insert_default();
    for key in ["queue_mode_enabled", "queue_v2_enabled"] {
        settings.insert(key.into(), "true".into());
    }
    let role = |name: &str| {
        let builtin = match name {
            "Orchestrator" => Role::Orchestrator,
            "Pathfinder" => Role::Pathfinder,
            "Builder" => Role::Builder,
            _ => return None,
        };
        Some(SessionDelegationRole {
            name: name.into(),
            builtin: Some(builtin),
            ..SessionDelegationRole::default()
        })
    };
    let started = |by: &str| (!by.is_empty()).then(|| SessionID::new(by));
    let closed: Vec<ClosedDispatcher> = (agents.iter())
        .filter(|agent| agent.4 == "closed")
        .map(|(id, name, its, by, ..)| ClosedDispatcher {
            entry: SessionLedgerEntry {
                id: SessionID::new(*id),
                label: (*name).into(),
                agent: "claude".into(),
                directory: "/repo".into(),
                profile_id: ProfileID::new(PROFILE),
                closed_at: Some("2026-11-12T06:00:00Z".into()),
                ..SessionLedgerEntry::default()
            },
            delegation_role: role(its),
            dispatcher_session_id: started(by),
            ..ClosedDispatcher::default()
        })
        .collect();
    let closed_above = |by: &str| {
        let mut above = Vec::new();
        let mut at = SessionID::new(by);
        while let Some(next) = closed.iter().find(|closed| closed.entry.id == at) {
            above.push(next.clone());
            let Some(by) = &next.dispatcher_session_id else {
                break;
            };
            at = by.clone();
        }
        (!above.is_empty()).then_some(above)
    };
    let at = |minute: u32| format!("2026-11-12T08:{minute:02}:00Z");
    let mut asks = Vec::new();
    let mut sessions = Vec::new();
    for (id, name, its, by, doing, minute) in agents {
        let ask = Ask {
            id: format!("a-{id}"),
            session_id: SessionID::new(*id),
            subject: (*name).into(),
            base_dir: "/repo".into(),
            created_at: minute.map(at).unwrap_or_default(),
            ..Ask::default()
        };
        match *doing {
            "closed" => continue,
            "ask" => {
                asks.push(Ask {
                    id: (*id).into(),
                    session_id: SessionID::new("gone"),
                    ..ask
                });
                continue;
            }
            "asks" => asks.push(ask),
            _ => {}
        }
        let wire = match *doing {
            "snoozed" | "chief" => "idle",
            "asks" => "waiting_input",
            doing => doing,
        };
        sessions.push(Session {
            label: (*name).into(),
            delegation_role: role(its),
            dispatcher_session_id: started(by),
            closed_dispatchers: closed_above(by),
            chief_of_staff: (*doing == "chief").then_some(true),
            crew_member: (*doing == "chief").then(|| "chief".into()),
            turn_owed: minute.map(|_| true),
            turn_opened_at: minute.map(at),
            turn_snoozed_until: (*doing == "snoozed").then(|| "2026-11-13T09:00:00Z".into()),
            needs_you: (*doing == "asks").then(|| NeedsYou {
                since: minute.map(at).unwrap_or_default(),
                asks: Some(vec![format!("a-{id}")]),
            }),
            ..session(id, wire)
        });
    }
    let mut waits: Vec<&Queued> = agents.iter().filter(|agent| agent.5.is_some()).collect();
    waits.sort_by_key(|agent| agent.5);
    let order: Vec<&str> = waits.iter().map(|agent| agent.0).collect();
    state.queue_order = Some(home_order(&order));
    state.desktops = Some(
        (sessions.iter().enumerate())
            .map(|(n, session)| {
                let (id, pane_id) = (format!("work/desktop_{n}"), format!("p{n}"));
                let panes = vec![agent_pane(&id, &pane_id, session.id.as_str())];
                desktop(&id, &(n + 1).to_string(), pane(&pane_id), panes)
            })
            .collect(),
    );
    state.sessions = Some(sessions);
    state.asks = Some(asks);
    state
}

/// The queue's tree with agents at rest on thin lines, in the sidebar that attn draws and in the
/// Sessions module beside its Home tile, and a run that the user opened.
fn queue_tree(dark: bool) {
    for (name, agents) in QUEUE_TREES {
        let state = queue_tree_state(dark, agents);
        let mut narrow = state.clone();
        let settings = narrow.settings.get_or_insert_default();
        settings.insert("sidebar_width".into(), "200".into());
        for (state, wide) in [(state.clone(), ""), (narrow, "-narrow")] {
            let mut world = World::start_sized(scripted().state(state), window());
            press(&mut world, Action::SessionGoToDashboard);
            snap(&mut world, &format!("queue-tree-{name}{wide}"), dark);
        }
        let run = Target::key("queue-above.r-build");
        let opens = name == "closed-run";
        if opens {
            let mut world = World::start_sized(scripted().state(state.clone()), window());
            press(&mut world, Action::SessionGoToDashboard);
            click(&mut world, run);
            snap(&mut world, "queue-tree-open", dark);
        }
        let mut world = family_at_home(state);
        snap(&mut world, &format!("queue-tree-{name}-module"), dark);
        if opens {
            let line = "Build shared agents across two homes, 3 more agents";
            click(&mut world, Target::role("button").name(line));
            snap(&mut world, "queue-tree-open-module", dark);
        }
    }
}

/// A desktop at home that the Sessions module draws, its sidebar and its title bar.
fn family_at_home(mut state: InitialStateMessage) -> World {
    let settings = state.settings.get_or_insert_default();
    settings.insert("sidebar.screen".into(), "sessions/sessions".into());
    let mut world = on_home(state);
    let mut sessions = built_in_screen(
        "sessions",
        "sessions",
        built_in_files!("sessions": "sessions.luau", "home.luau", "home_bands.luau", "rules.luau", "desktops.luau", "groups.luau", "row.luau", "tree.luau", "bar.luau"),
    );
    sessions.screens[0].place = attn_protocol::ModulePlace::Sidebar;
    for (name, place, at) in [
        ("home", attn_protocol::ModulePlace::Tile, None),
        (
            "bar",
            attn_protocol::ModulePlace::TitleBar,
            Some(attn_protocol::ModuleAt::Middle),
        ),
    ] {
        sessions.screens.push(attn_protocol::ModuleScreen {
            name: name.into(),
            place,
            at,
            script: Some(format!("{name}.luau")),
            ..attn_protocol::ModuleScreen::default()
        });
    }
    world.daemon.emit(sessions);
    world.settle();
    world
}

fn queue_family_module(dark: bool) {
    for (folded, name) in [
        (false, "queue-family-module-expand"),
        (true, "queue-family-module-fold"),
    ] {
        let mut world = family_at_home(queue_family_state(dark, folded, 0));
        snap(&mut world, name, dark);
    }
}

/// The agent search while the queue takes home's order: with the sidebar, and without it under the
/// waiting count, where the pointer opens it first.
fn queue_family_picker(dark: bool) {
    let point_at = |world: &mut World, key: &str| {
        world.gesture(|app| {
            let at = app.runtime.find(key).unwrap_or_else(|| panic!("no {key}"));
            app.move_to(at);
        });
        world.settle();
    };
    let of_module = "tile.titlebar.sessions:bar:sessions-bar.pill";
    let builder = "palette.row.agent:f-mail";

    let mut world = family_at_home(queue_family_state(dark, false, 0));
    press(&mut world, Action::UiActionMenu);
    snap(&mut world, "queue-family-pick-all", dark);
    world.gesture(|app| app.type_text("spring release"));
    tap(&mut world, Key::Down);
    snap(&mut world, "queue-family-pick", dark);
    tap(&mut world, Key::Escape);
    press(&mut world, Action::SessionToggleSidebar);
    world.settle();
    point_at(&mut world, of_module);
    snap(&mut world, "queue-family-module-peek", dark);
    point_at(&mut world, builder);
    snap(&mut world, "queue-family-module-row-peek", dark);
    press(&mut world, Action::UiActionMenu);
    world.gesture(|app| app.type_text("spring release"));
    tap(&mut world, Key::Down);
    snap(&mut world, "queue-family-module-pick-hidden", dark);

    let mut world = World::start_sized(
        scripted().state(queue_family_state(dark, false, 24)),
        window(),
    );
    press(&mut world, Action::SessionGoToDashboard);
    press(&mut world, Action::SessionToggleSidebar);
    world.settle();
    point_at(&mut world, "queue-bar.pill");
    point_at(&mut world, builder);
    snap(&mut world, "queue-family-row-peek", dark);
    press(&mut world, Action::UiActionMenu);
    world.gesture(|app| app.type_text("level 27"));
    snap(&mut world, "queue-family-pick-deep", dark);
}

/// The desktop list, with the queue off: a family on one desktop while Queue v2 is on, then off.
fn queue_family_desktops(dark: bool) {
    for (on, name) in [
        (true, "queue-family-desktops"),
        (false, "queue-family-desktops-v2-off"),
    ] {
        let mut state = queue_family_state(dark, false, 0);
        let settings = state.settings.get_or_insert_default();
        settings.insert("queue_mode_enabled".into(), "false".into());
        settings.insert("queue_v2_enabled".into(), on.to_string());
        state.queue_order = None;
        let together = |id: &str, title: &str, agents: &[&str]| {
            let panes: Vec<_> = (agents.iter())
                .map(|agent| agent_pane(id, &format!("p-{agent}"), agent))
                .collect();
            let tree = (agents.iter().rev())
                .map(|agent| pane(&format!("p-{agent}")))
                .reduce(|below, above| {
                    json!({"type": "split", "split_id": format!("under-{}", above["pane_id"]),
                           "direction": "vertical", "ratio": 0.5, "ratio_mode": "automatic",
                           "children": [above, below]})
                })
                .expect("a desktop with agents");
            desktop(id, title, tree, panes)
        };
        let family = ["f-lead", "f-pay", "f-mail", "f-search", "f-night"];
        state.desktops = Some(vec![
            together("work/desktop_1", "1", &family),
            together("work/desktop_2", "2", &["f-price", "f-check"]),
        ]);
        let mut world = World::start_sized(scripted().state(state), window());
        world.open_desktop();
        snap(&mut world, name, dark);
    }
}

/// An agent's asks inside its tile: a question, a notice, then the agent, which waits too.
fn queue_v2_tile(dark: bool, beside: bool) {
    let mut state = initial(dark, document_tile("m", "/repo/plan.md"), vec![]);
    if !beside && let Some(desktops) = &mut state.desktops {
        desktops[0] = desktop(
            DESKTOP,
            "1",
            pane("a"),
            vec![agent_pane(DESKTOP, "a", "s0")],
        );
    }
    let settings = state.settings.get_or_insert_default();
    settings.insert("queue_mode_enabled".into(), "true".into());
    settings.insert("queue_v2_enabled".into(), "true".into());
    let choices = ["Canary first", "All at once"].map(|label| attn_protocol::AskChoice {
        label: label.into(),
        ..Default::default()
    });
    let part = |markdown: &str| AskPart {
        markdown: Some(markdown.into()),
        ..AskPart::default()
    };
    let asked = |key: &str, prompt: &str| AskPart {
        question: Some(AskQuestion {
            key: key.into(),
            kind: attn_protocol::AskQuestionKind::One,
            prompt: prompt.into(),
            choices: choices.to_vec(),
            recommended: Some("Canary first".into()),
            ..AskQuestion::default()
        }),
        ..AskPart::default()
    };
    let ask = |id: &str, subject: &str, at: &str, parts: Vec<AskPart>| Ask {
        id: id.into(),
        session_id: attn_protocol::SessionID::new("s0"),
        subject: subject.into(),
        base_dir: "/repo".into(),
        created_at: at.into(),
        parts,
        ..Ask::default()
    };
    state.asks = Some(vec![
        ask(
            "a-rollout",
            "How should the release roll out?",
            "2026-11-12T07:30:00Z",
            vec![
                part(
                    "The release is built and its checks pass. A canary takes an hour longer and shows a bad build to one machine in twenty.",
                ),
                asked("q1", "How should it reach the machines?"),
                asked("q2", "And the next one?"),
            ],
        ),
        ask(
            "a-flaky",
            "The flaky test is fixed",
            "2026-11-12T07:40:00Z",
            vec![part("It waited on a clock. Now it waits on the reply.")],
        ),
    ]);
    let agent = &mut state.sessions.get_or_insert_default()[0];
    agent.state = attn_protocol::SessionState::PendingApproval;
    agent.turn_owed = Some(true);
    agent.turn_opened_at = Some("2026-11-12T07:45:00Z".into());
    agent.needs_you = Some(attn_protocol::NeedsYou {
        since: "2026-11-12T07:30:00Z".into(),
        asks: Some(vec!["a-rollout".into(), "a-flaky".into()]),
    });
    state.queue_order = Some(home_order(&["s0"]));
    let mut world = World::start_sized(scripted().state(state), window());
    press(&mut world, Action::SessionJumpToWaiting);
    print_colors(&mut world);
    let name = |what: &str| match beside {
        true => format!("queue-v2-{what}-beside"),
        false => format!("queue-v2-{what}"),
    };
    snap(&mut world, &name("ask"), dark);
    click(&mut world, Target::key("tile.a.track.a-flaky"));
    snap(&mut world, &name("notice"), dark);
    click(&mut world, Target::key("tile.a.track.agent"));
    snap(&mut world, &name("agent"), dark);
}

fn title_bar_critical(dark: bool, sidebar_hidden: bool) {
    let feed = vec![
        Notification {
            id: "n1".into(),
            kind: "task_failed".into(),
            severity: attn_protocol::NotificationSeverity::Critical,
            title: "The nightly review automation failed three times in a row and stopped retrying"
                .into(),
            body: "exit status 1".into(),
            created_at: "2026-11-12T08:00:00Z".into(),
            ..Notification::default()
        },
        Notification {
            id: "n2".into(),
            kind: "task_failed".into(),
            severity: attn_protocol::NotificationSeverity::Warning,
            title: "A delegate's worktree could not be cleaned".into(),
            body: "busy".into(),
            created_at: "2026-11-12T07:00:00Z".into(),
            ..Notification::default()
        },
    ];
    let mut world = queue_seeded_and(dark, false, sidebar_hidden, 3, move |daemon| {
        daemon.on("notification_list", move |r: &Request| {
            message(NotificationListResultMessage {
                request_id: r["request_id"].as_str().unwrap_or_default().into(),
                success: true,
                notifications: Some(feed.clone()),
                unread_count: 2,
                unread_critical_count: 1,
                critical_title: Some(feed[0].title.clone()),
                ..NotificationListResultMessage::new()
            })
        });
    });
    assert!(
        sidebar_hidden
            || world
                .screen()
                .find(Target::key("sidebar.critical"))
                .is_some(),
        "the critical strip shows above the sidebar's rows"
    );
    let name = if sidebar_hidden {
        "title-bar-critical-bar"
    } else {
        "title-bar-critical-sidebar"
    };
    snap(&mut world, name, dark);
}

fn queue_bar_crowded(dark: bool) {
    let mut world = queue_seeded(dark, false, true, 11);
    world.resize((800.0, window().1));
    assert!(
        world
            .screen()
            .find(Target::key("queue-bar.desktop.2"))
            .is_none(),
        "the bar crowds"
    );
    snap(&mut world, "queue-bar-crowded", dark);
}

fn chrome_smallest(dark: bool) {
    for queue in [false, true] {
        let mut state = initial(dark, document_tile("m", "/repo/plan.md"), vec![]);
        state.crew = Some(crew());
        let sessions = state.sessions.get_or_insert_default();
        sessions[0].label = "attn--ds-page-blocks-delegation-appearance-landing-two".into();
        sessions[1].label = "社内プラットフォームの観測性をすべてのプロファイルで見直す".into();
        if queue {
            for session in sessions.iter_mut().take(2) {
                session.state = attn_protocol::SessionState::WaitingInput;
                session.turn_owed = Some(true);
                session.turn_opened_at = Some("2026-11-12T08:55:00Z".into());
            }
        }
        if let Some(desktop) = state.desktops.get_or_insert_default().get_mut(1) {
            desktop.name = "Design system review with the Orchestrator and five Builders".into();
        }
        let settings = state.settings.get_or_insert_default();
        settings.insert("uiScale".to_owned(), "1.5".to_owned());
        if queue {
            settings.insert("queue_mode_enabled".to_owned(), "true".to_owned());
        }
        let mut world = World::start_sized(scripted().state(state), (800.0, 600.0));
        let (flow, row) = if queue {
            ("queue", "queue-turn.s0")
        } else {
            world.open_desktop();
            ("desktop", "sidebar.session.s0")
        };
        snap(&mut world, &format!("chrome-smallest-{flow}"), dark);
        let [x, y, w, h] = world.rect(row).map(|v| v as f32);
        world.gesture(|app| app.move_to((x + w / 4.0, y + h / 2.0)));
        snap(&mut world, &format!("chrome-smallest-{flow}-hover"), dark);
        world.gesture(|app| app.move_to((790.0, 590.0)));
        let target = if queue { "sidebar.queue" } else { row }.to_owned();
        world.gesture(|app| app.update(move |_, tx| tx.focus(target.clone(), true)));
        snap(&mut world, &format!("chrome-smallest-{flow}-focus"), dark);
    }
}

fn rail(dark: bool) {
    let mut world =
        start(scripted().state(initial(dark, document_tile("m", "/repo/plan.md"), vec![])));
    click(&mut world, Target::key("titlebar.sidebar"));
    snap(&mut world, "rail", dark);
}

fn session_seeds(dark: bool) {
    let tended = |seed: Seed| Seed {
        claimed: true,
        tender: Some(PartyView {
            name: "Builder".into(),
            r#ref: attn_protocol::PartyRef::new("session:s0"),
            session_id: Some(attn_protocol::SessionID::new("s0")),
        }),
        ..seed
    };
    let seeds = seeds()
        .into_iter()
        .map(|seed| match seed.id.as_str() {
            "s-one" | "s-two" => tended(seed),
            _ => seed,
        })
        .collect();
    let mut world =
        start(scripted().state(initial(dark, document_tile("m", "/repo/plan.md"), seeds)));
    deliver(&mut world, "/repo/plan.md", DOCUMENT, None);
    click(&mut world, Target::key("tile.a.seed"));
    snap(&mut world, "session-seeds", dark);
}

fn document_alone(dark: bool, path: &str) -> World {
    let mut state = initial(dark, document_tile("m", path), vec![]);
    if let Some(first) = state.desktops.as_mut().and_then(|d| d.first_mut()) {
        first.tree_json = document_tile("m", path).to_string();
        first.panes.clear();
        first.active_pane_id = "m".into();
    }
    start(scripted().state(state))
}

fn markdown_reader(dark: bool) {
    let mut world = document_alone(dark, "/repo/notes.md");
    deliver(&mut world, "/repo/notes.md", NOTES, None);
    snap(&mut world, "markdown-reader", dark);
}

fn chat_beside(dark: bool, load: Value, calls: Value) -> World {
    chat_beside_answering(dark, load, calls, |_| {})
}

fn chat_beside_answering(
    dark: bool,
    load: Value,
    calls: Value,
    answering: impl FnOnce(&Daemon),
) -> World {
    let mut state = initial(dark, pane("c"), vec![]);
    let chat = Session {
        agent: "opencode".into(),
        label: "Chat about the parser".into(),
        ..session("chat", "idle")
    };
    state.sessions.get_or_insert_default().push(chat);
    if let Some(desktops) = state.desktops.as_mut() {
        desktops[0].panes.push(DesktopPane {
            desktop_id: DESKTOP.into(),
            pane_id: "c".into(),
            session_id: attn_protocol::SessionID::new("chat"),
            title: "Chat about the parser".into(),
            kind: attn_protocol::LayoutPaneKind::Chat,
            ..DesktopPane::default()
        });
        desktops[0].active_pane_id = "c".into();
    }
    let daemon = scripted().state(state);
    daemon.answer_in_turn(
        "chat_rows",
        [attn_testkit::Answer::Rows(json!({"rows": calls}))],
    );
    answering(&daemon);
    let mut world = start(daemon);
    let watched = world.daemon.sent_of("chat_watch");
    let Some(courier) = watched.first().and_then(|watch| watch["courier"].as_str()) else {
        return world;
    };
    let courier = courier.to_owned();
    world.daemon.deliver(&courier, 1, true, &load);
    world.settle();
    world
}

fn chat_timeline(rows: Value, state: Value) -> Value {
    json!([{"_tag": "timeline", "timeline": {"conversation": "c1", "rows": rows, "state": state}}])
}

fn chat_state(status: &str) -> Value {
    json!({"status": status, "since": 0, "model": {"harness": "opencode", "model": "claude-opus-5-5", "effort": "high"},
           "inbox": [], "tokens": 48210})
}

fn chat_call(id: &str, kind: &str, name: &str, subject: &str, status: &str) -> Value {
    json!({"_tag": "call", "id": id, "entry": 3, "kind": kind, "name": name, "subject": subject,
           "status": status, "ms": 1400})
}

const CHAT_ANSWER: &str = "The parser dropped the last token when a line ended without a newline. \
The loop now reads to the end of the input:

```rust
while let Some(token) = tokens.next() {
    out.push(token);
}
```

- `parse_line` keeps the final token
- the two new tests cover a file with and without a trailing newline";

fn chat_tile(dark: bool) {
    let mut edit = chat_call("c2", "edit", "edit", "src/parser.rs", "done");
    edit["diff"] = json!({"added": 3, "removed": 2, "patch": " fn parse_line(line: &str) {\n-    let tokens = split(line);\n-    tokens.pop();\n+    let tokens = split(line);\n+    let mut out = Vec::new();\n+    out.extend(tokens);\n }"});
    let mut run = chat_call("c3", "execute", "bash", "cargo test -p parser", "done");
    run["output"] = json!({"text": "running 14 tests\ntest result: ok. 14 passed; 0 failed"});
    let calls = json!([
        chat_call("c1", "read", "read", "src/parser.rs", "done"),
        edit,
        run
    ]);
    let rows = json!([
        {"_tag": "user", "id": "u1", "entry": 1, "text": "The parser drops the last token of a file with no trailing newline. Can you fix it?"},
        {"_tag": "work", "id": "w1", "from": 2, "to": 5, "calls": {"read": 1, "edit": 1, "execute": 1}, "files": 1, "ms": 16000},
        {"_tag": "assistant", "id": "a1", "entry": 6, "text": CHAT_ANSWER},
        {"_tag": "user", "id": "u2", "entry": 7, "text": "Thanks, and the lexer?"},
        {"_tag": "end", "id": "e1", "entry": 8, "outcome": "failed",
         "failure": {"kind": "unknown", "text": "Something went wrong.", "details": "the provider closed the stream", "steps": ["retry", "details"]}},
    ]);
    let mut world = chat_beside(dark, chat_timeline(rows, chat_state("idle")), calls);
    for key in [
        Key::Home,
        Key::Down,
        Key::Down,
        Key::Enter,
        Key::Down,
        Key::Down,
        Key::Enter,
    ] {
        world.gesture(|app| {
            app.key(KeyEvent {
                key,
                mods: Mods::default(),
            })
        });
        world.settle();
    }
    snap(&mut world, "chat-tile", dark);
}

fn chat_limits(dark: bool) {
    let limit = |name: &str, period: i64, percent: i64, left: i64| {
        let resets_at = attn_testkit::WALL_START_MS / 1000 + left * 60;
        json!({"name": name, "serves": [], "percent": percent, "minutes": period, "resets_at": resets_at})
    };
    let five_hours = || limit("5-hour", 300, 62, 108);
    let week = || limit("weekly", 7 * 1440, 47, 4 * 1440 + 360);
    let month = || limit("monthly", 30 * 1440, 22, 12 * 1440);
    let reached = || limit("5-hour", 300, 100, 108);
    let low = || limit("weekly", 7 * 1440, 74, 4 * 1440 + 360);
    for (name, limits, tile) in [
        ("chat-limits", json!([five_hours(), week()]), None),
        ("chat-limits-week", json!([week()]), None),
        (
            "chat-limits-three",
            json!([five_hours(), week(), month()]),
            None,
        ),
        ("chat-limits-reached", json!([reached(), low()]), None),
        (
            "chat-limits-narrow",
            json!([five_hours(), week()]),
            Some(300.0),
        ),
    ] {
        let rows = json!([
            {"_tag": "user", "id": "u1", "entry": 1, "text": "Fix the parser"},
            {"_tag": "assistant", "id": "a1", "entry": 2, "text": CHAT_ANSWER},
        ]);
        let mut state = chat_state("idle");
        state["context"] = json!(209_000);
        state["contextWindow"] = json!(1_000_000);
        state["compactThreshold"] = json!(967_000);
        state["permission"] = json!({"mode": "yolo", "modes": ["accept_edits", "yolo"]});
        state["limits"] = limits;
        let mut world = chat_beside(dark, chat_timeline(rows, state), json!([]));
        if let Some(wide) = tile {
            let mut all = window().0;
            while world.rect("tile.c")[2] as f32 > wide {
                all -= world.rect("tile.c")[2] as f32 - wide;
                world.resize((all, window().1));
                world.settle();
            }
        }
        snap(&mut world, name, dark);
        world.gesture(|app| app.click(Target::key("tile.c.limits")));
        world.advance(std::time::Duration::from_secs(1));
        snap(&mut world, &format!("{name}-card"), dark);
    }
}

fn chat_live_calls(dark: bool) {
    let ran = |id: &str, entry: i64, says: &str, command: &str, status: &str| {
        let mut call = chat_call(id, "execute", "Bash", command, status);
        call["entry"] = json!(entry);
        call["summary"] = json!(says);
        call
    };
    let mut tests = ran(
        "c9",
        12,
        "Run the parser's tests",
        "cd native && cargo test -p parser --test lines",
        "failed",
    );
    tests["command"] = json!({"text": "cd native && cargo test -p parser --test lines\n  -- --nocapture trailing_newline"});
    tests["output"] = json!({"text": "running 14 tests\ntest result: FAILED. 13 passed; 1 failed"});
    let rows = json!([
        {"_tag": "user", "id": "u1", "entry": 1, "text": "The parser drops the last token of a file with no trailing newline. Can you fix it?"},
        {"_tag": "assistant", "id": "a1", "entry": 2, "text": "I'll find where the line is split and check who calls it."},
        ran("c3", 3, "List the parser's sources", "ls -la native/crates/parser/src", "done"),
        chat_call("c4", "read", "Read", "src/parser.rs", "done"),
        {"_tag": "reasoning", "id": "t5", "entry": 5, "text": "`parse_line` pops the last token before it checks for a newline, so a file that ends without one loses a word. The caller in `lexer.rs` may rely on that.\n\nI should read it before changing anything."},
        ran("c6", 6, "Find every caller of parse_line", "rg -n 'parse_line' native/crates", "done"),
        chat_call("c7", "read", "Read", "src/lexer.rs", "done"),
        {"_tag": "reasoning", "id": "t8", "entry": 8, "text": "**Confirming that nothing relies on `parse_line`**\n\nThe fix is to drop the `pop`, then run the tests."},
        chat_call("c8", "edit", "Edit", "src/parser.rs", "done"),
        tests,
        ran("c10", 13, "Run the one failing test with its output", "cargo test -p parser trailing_newline", "running"),
    ]);
    let mut state = chat_state("working");
    state["since"] = json!(attn_testkit::WALL_START_MS - 74_000);
    let mut world = chat_beside(dark, chat_timeline(rows, state), json!([]));
    snap(&mut world, "chat-live-calls", dark);
    click(&mut world, Target::key("tile.c.chat.live_calls"));
    click(&mut world, Target::key("chat.chat.c9"));
    snap(&mut world, "chat-live-calls-open", dark);
}

fn chat_live_thoughts(dark: bool) {
    let ran = |id: &str, entry: i64, says: &str, command: &str, status: &str, ms: i64| {
        let mut call = chat_call(id, "execute", "Bash", command, status);
        call["entry"] = json!(entry);
        call["summary"] = json!(says);
        call["ms"] = json!(ms);
        call
    };
    let rows = json!([
        {"_tag": "user", "id": "u1", "entry": 1, "text": "Implement run ownership in drive-attn so killing a test run stops only the helpers it spawned, and verify on macOS and Linux."},
        {"_tag": "reasoning", "id": "t0", "entry": 2, "text": "**Finishing two.py**"},
        {"_tag": "assistant", "id": "a1", "entry": 3, "text": "The interruption test passed with a real Android emulator, Xvfb, and attn daemon. A second run stayed usable. The review also found a macOS cleanup edge case I am hardening now."},
        {"_tag": "assistant", "id": "a2", "entry": 4, "text": "Hardened macOS `kill -KILL` cleanup for helpers that ignore `SIGTERM`, and verified the Ubuntu 24.04 runner cleans up isolated cgroups without inherited `XDG_RUNTIME_DIR`."},
        {"_tag": "assistant", "id": "a3", "entry": 5, "text": "Shellcheck, script tests, and Go harness checks all passed. Checking Android emulator port contention on `ai-sandbox` next because the isolated `two.py` check failed."},
        {"_tag": "reasoning", "id": "t1", "entry": 6, "text": "**Verifying race-condition behavior**\n\n**Guarding helper termination**"},
        ran("c1", 7, "Inspect instance normalization and drive-attn diff", "git diff -- .agents/skills/drive-attn/scripts/run.sh", "done", 340),
        {"_tag": "reasoning", "id": "t2", "entry": 8, "text": "**Ensuring Linux output test**\n\n**Checking Mac watcher cleanup**"},
        {"_tag": "reasoning", "id": "t3", "entry": 9, "text": "**Testing modified scripts**"},
        ran("c2", 10, "Run shellcheck, drive-attn tests, and Go harness checks", "shellcheck .agents/skills/drive-attn/scripts/*.sh", "done", 14),
        {"_tag": "reasoning", "id": "t4", "entry": 11, "text": "**Checking shell quoting paths**\n\n**Verifying write-env quoting**"},
        {"_tag": "reasoning", "id": "t5", "entry": 12, "text": "**Running pre/post checks**"},
        {"_tag": "reasoning", "id": "t6", "entry": 13, "text": "**Checking script links**\n\n**Testing TERM cancellation**"},
        ran("c3", 14, "Check test output tail and worktree status", "git status -sb", "done", 890),
        {"_tag": "reasoning", "id": "t7", "entry": 15, "text": "**Reviewing cleanup test**\n\n**Evaluating CI test selection**"},
        {"_tag": "reasoning", "id": "t8", "entry": 16, "text": "**Running the attention test**\n\n**Checking CI script paths**"},
        ran("c4", 17, "Verify CI pass-records keys for modified scripts", "rg -n 'drive-attn' .github/", "done", 410),
        {"_tag": "reasoning", "id": "t9", "entry": 18, "text": "**Checking Android port contention**"},
        ran("c5", 19, "Check ADB and emulator sockets on ai-sandbox", "ssh ai-sandbox 'ss -tlnp | grep 555'", "failed", 210),
        {"_tag": "reasoning", "id": "t10", "entry": 20, "text": "**Checking process IDs**"},
        ran("c6", 21, "Inspect drive-attn env exports and PIDs on ai-sandbox", "ssh ai-sandbox 'ps -eo pid,ppid,cmd | grep drive-attn'", "running", 190),
    ]);
    let mut state = chat_state("working");
    state["since"] = json!(attn_testkit::WALL_START_MS - 4_254_000);
    state["stopTarget"] = json!({"conversation": "c1", "entry": 1});
    state["model"] = json!({"harness": "attnx", "model": "openai/gpt-6.3-astra", "effort": "high"});
    state["context"] = json!(68_800);
    state["contextWindow"] = json!(272_000);
    let mut world = chat_beside_answering(dark, chat_timeline(rows, state), json!([]), |daemon| {
        attnx_answers(daemon, dark, true)
    });
    snap(&mut world, "chat-live-thoughts", dark);
    click(&mut world, Target::key("tile.c.chat.live_calls"));
    snap(&mut world, "chat-live-thoughts-open", dark);
}

fn chat_background(dark: bool) {
    let jobs = [
        ("Run the two failing home-move tests on unmodified main", 27),
        ("Run the related Go tests on the fixed branch", 20),
        ("Review the paste change for missed surfaces", 18),
        (
            "Run the app chat tests, then install the test instance and paste a large screenshot into a chat",
            16,
        ),
    ];
    let background = |jobs: &[(&str, i64)]| -> Value {
        (jobs.iter().enumerate())
            .map(|(i, (said, minutes))| {
                json!({"id": format!("b{i}"), "kind": if i == 2 { "agent" } else { "command" }, "description": said,
                       "since": attn_testkit::WALL_START_MS - minutes * 60_000})
            })
            .collect()
    };
    let rows = json!([
        {"_tag": "user", "id": "u1", "entry": 1, "text": "Paste a screenshot into the chat's composer. Can you make that work?"},
        {"_tag": "assistant", "id": "a1", "entry": 2, "text": "Pasting works. Two home-move tests failed on this machine before my change, so I'm running them on unmodified main.\n\nWhen the runs finish, I'll paste screenshots in a separate test copy of the app, then land it."},
    ]);
    let mut state = chat_state("idle");
    state["background"] = background(&jobs);
    let mut world = chat_beside(dark, chat_timeline(rows.clone(), state.clone()), json!([]));
    snap(&mut world, "chat-background", dark);
    click(&mut world, Target::key("tile.c.chat.background"));
    snap(&mut world, "chat-background-open", dark);

    state["background"] = background(&jobs[..1]);
    let mut world = chat_beside(dark, chat_timeline(rows.clone(), state.clone()), json!([]));
    snap(&mut world, "chat-background-one", dark);

    state["background"] = background(&jobs);
    state["status"] = json!("working");
    state["since"] = json!(attn_testkit::WALL_START_MS - 12_000);
    let mut world = chat_beside(dark, chat_timeline(rows, state), json!([]));
    snap(&mut world, "chat-background-working", dark);
    click(&mut world, Target::key("tile.c.chat.background"));
    snap(&mut world, "chat-background-working-open", dark);
}

/// A chat whose program makes calls of its own: it runs, one of its calls waits for an answer, then
/// it goes on in the background while the chat works, a stop comes too late for it, and a stop ends it
/// while a call that offers neither act runs.
fn chat_program(dark: bool) {
    let program = |status: &str, can: Value, waiting: Option<i64>| {
        let mut call = chat_call(
            "p1",
            "execute",
            "codemode",
            "const logs = await tools.bash({command: 'make test'})",
            status,
        );
        call["entry"] = json!(3);
        call["summary"] = json!("Watch the build and its tests");
        call["calls"] = json!({"execute": 2, "read": 1});
        call["to"] = json!(6);
        call["can"] = can;
        if let Some(waiting) = waiting {
            call["waiting"] = json!(waiting);
        }
        call
    };
    let said = json!({"_tag": "assistant", "id": "a1", "entry": 2,
                      "text": "I'll watch the build and go on with the release notes meanwhile."});
    let user = json!({"_tag": "user", "id": "u1", "entry": 1,
                      "text": "Build the release and write its notes."});
    let mut nested = chat_call("n1", "execute", "bash", "make test", "running");
    nested["entry"] = json!(6);
    nested["approval"] = json!({"state": "waiting"});
    let held = json!([nested]);
    let mut state = chat_state("working");
    state["since"] = json!(attn_testkit::WALL_START_MS - 42_000);
    state["stopTarget"] = json!({"conversation": "c1", "entry": 1});
    state["model"] = json!({"harness": "attnx", "model": "openai/gpt-6.3-astra", "effort": "high"});
    let both = json!(["stop", "background"]);
    let rows = json!([user, said, program("running", both.clone(), None)]);
    let mut world = chat_beside(dark, chat_timeline(rows, state.clone()), json!([]));
    snap(&mut world, "chat-program-runs", dark);

    let rows = json!([user, said, program("running", both, Some(1))]);
    let mut world = chat_beside(dark, chat_timeline(rows, state.clone()), held);
    snap(&mut world, "chat-program-asks", dark);

    state["background"] = json!([{"id": "p1", "call": "p1", "kind": "command",
        "description": "Watch the build and its tests",
        "since": attn_testkit::WALL_START_MS - 30_000, "can": ["stop"]}]);
    let mut read = chat_call("c7", "read", "read", "CHANGELOG.md", "running");
    read["entry"] = json!(7);
    let rows = json!([user, said, program("done", json!(["stop"]), None), read]);
    let too_late = |daemon: &Daemon| {
        let why = "This call is no longer running.";
        let refused = json!({"event": "chat_result", "success": false, "failure": {
            "kind": "unknown", "text": "Something went wrong.", "details": why,
            "steps": ["retry", "details"]}});
        daemon.answer_in_turn("chat_stop", [attn_testkit::Answer::Reply(refused)]);
    };
    let load = chat_timeline(rows, state.clone());
    let mut world = chat_beside_answering(dark, load, json!([]), too_late);
    snap(&mut world, "chat-program-moved", dark);
    click(&mut world, Target::key("tile.c.chat.call.stop.p1"));
    snap(&mut world, "chat-program-refused", dark);

    state["background"] = json!([]);
    let plain = json!({"_tag": "call", "id": "c8", "entry": 8, "kind": "execute", "name": "bash",
        "subject": "make release-notes", "summary": "Write the release notes", "status": "running"});
    let rows = json!([user, said, program("interrupted", Value::Null, None), plain]);
    let mut world = chat_beside(dark, chat_timeline(rows, state), json!([]));
    click(&mut world, Target::key("tile.c.chat.live_calls"));
    snap(&mut world, "chat-program-stopped", dark);
}

fn compaction_line(event: &str, text: &str, ago_ms: i64) -> Value {
    json!({"_tag": "notice", "id": "k1", "entry": 5, "event": event, "text": text,
           "at": attn_testkit::WALL_START_MS - ago_ms})
}

fn chat_compaction_claude(dark: bool) {
    let rows = json!([
        {"_tag": "user", "id": "u1", "entry": 1, "text": "Can you book the dentist for Tuesday morning? Dr Lind, same as last time."},
        {"_tag": "assistant", "id": "a2", "entry": 2, "text": "Booked with Dr Lind for Tuesday at 10:00, with a reminder at 09:15."},
        {"_tag": "user", "id": "u3", "entry": 3, "text": "Thanks. And remind me that the bins go out Wednesday from now on, not Tuesday."},
        {"_tag": "assistant", "id": "a4", "entry": 4, "text": "Noted: bins go out on Wednesday evenings from now on. I'll remind you at 19:00 each Wednesday."},
        compaction_line("compacted", "Compacted while idle · 412k → 38k tokens", (11 * 60 + 21) * 60_000),
        {"_tag": "user", "id": "u6", "entry": 6, "text": "What's on Tuesday?"},
        {"_tag": "assistant", "id": "a7", "entry": 7, "text": "The dentist with Dr Lind at 10:00. I'll remind you at 09:15."},
    ]);
    let state = json!({"status": "idle", "model": {"harness": "claude", "model": "opus-5-5", "effort": "high"},
                       "tokens": 2_400_000, "context": 38_000, "contextWindow": 1_000_000, "compactThreshold": 967_000});
    let mut world = chat_beside(dark, chat_timeline(rows, state), json!([]));
    snap(&mut world, "chat-compaction-claude", dark);
}

fn chat_compacting_codex(dark: bool) {
    let rows = json!([
        {"_tag": "user", "id": "u1", "entry": 1, "text": "Find me a train to Gothenburg on Friday that gets in before 10."},
        {"_tag": "assistant", "id": "a2", "entry": 2, "text": "The 07:05 from Stockholm Central arrives 10:08; the 06:10 arrives 09:12. I'd take the 06:10. Want me to hold a seat?"},
        compaction_line("compacting", "Compacting when full…", 18_000),
    ]);
    let state = json!({"status": "compacting", "since": attn_testkit::WALL_START_MS - 18_000,
                       "model": {"harness": "codex", "model": "gpt-5.5", "effort": "high"},
                       "tokens": 1_100_000, "context": 212_000, "contextWindow": 258_400, "compactThreshold": 231_200});
    let mut world = chat_beside(dark, chat_timeline(rows, state), json!([]));
    snap(&mut world, "chat-compacting-codex", dark);
}

fn chat_compaction_agy(dark: bool) {
    let rows = json!([
        {"_tag": "user", "id": "u1", "entry": 1, "text": "Anything new from the school?"},
        {"_tag": "assistant", "id": "a2", "entry": 2, "text": "One message: the Friday trip moved to next week. Nothing else."},
        compaction_line("compacted", "Compacted on request · from 412k tokens", 45 * 60_000),
        {"_tag": "user", "id": "u6", "entry": 6, "text": "Thanks. Is Monday clear?"},
        {"_tag": "assistant", "id": "a7", "entry": 7, "text": "Monday is clear; nothing new in the inbox."},
    ]);
    let state = json!({"status": "idle", "model": {"harness": "agy", "model": "gemini-4-neon-high"},
                       "tokens": 3_000_000, "context": 29_000, "contextWindow": 1_000_000});
    let mut world = chat_beside(dark, chat_timeline(rows, state), json!([]));
    snap(&mut world, "chat-compaction-agy", dark);
}

fn serve_marks(daemon: &Daemon) {
    daemon.on("harness_logo", |r: &Request| {
        let (view, body) = match r["hash"].as_str().unwrap_or_default() {
            "mark-claude" => (
                257.0,
                include_str!("../../../../internal/harness/internal/marks/claude.svg"),
            ),
            "mark-openai" => (
                411.0,
                include_str!("../../../../internal/harness/internal/marks/openai.svg"),
            ),
            _ => (
                24.0,
                include_str!("../../../../internal/harness/internal/marks/antigravity.svg"),
            ),
        };
        message(attn_protocol::HarnessLogoResultMessage {
            request_id: r["request_id"].as_str().unwrap_or_default().into(),
            success: true,
            logo: Some(attn_protocol::HarnessLogo {
                body: body.into(),
                view,
            }),
            ..attn_protocol::HarnessLogoResultMessage::new()
        })
    });
}

fn chat_model_picker(dark: bool) {
    let states = ["closed", "open", "models", "effort", "search", "setup"];
    for state in states {
        let name = format!("picker-chat-{state}");
        if !drawing(&name) {
            continue;
        }
        let rows = json!([
            {"_tag": "user", "id": "u1", "entry": 1, "text": "The parser drops the last token of a file with no trailing newline. Can you fix it?"},
            {"_tag": "assistant", "id": "a1", "entry": 2, "text": CHAT_ANSWER},
        ]);
        let mut chat = chat_state("idle");
        chat["model"] = json!({"harness": "opencode", "model": "opus", "effort": "high"});
        let mut world =
            chat_beside_answering(dark, chat_timeline(rows, chat), json!([]), |daemon| {
                let mut list = attn_testkit::built_in_harnesses();
                list.push(attn_protocol::Harness {
                    id: "opencode".into(),
                    name: "OpenCode".into(),
                    chat: Some(attn_protocol::HarnessAdapter {
                        installation: attn_protocol::HarnessInstallation::Installed,
                        offered: true,
                        options: attn_protocol::HarnessOptions {
                            discovery: true,
                            model_pin: true,
                            effort_pin: true,
                            ..attn_protocol::HarnessOptions::default()
                        },
                        ..attn_protocol::HarnessAdapter::default()
                    }),
                    ..Default::default()
                });
                daemon.set_harnesses(list);
                serve_marks(daemon);
                let provider = |id: &str, name: &str, status: &str| attn_protocol::ChatProvider {
                    id: id.into(),
                    name: name.into(),
                    kind: id.into(),
                    status: attn_protocol::ChatProviderStatus::from_wire(status),
                    logo: Some(format!("mark-{id}")),
                    sign_in: vec!["terminal".into()],
                    ..attn_protocol::ChatProvider::default()
                };
                daemon.on("chat_providers", move |_| {
                    message(attn_protocol::ChatProvidersResultMessage {
                        agent: "opencode".into(),
                        provider: Some(provider("claude", "Claude", "ready")),
                        success: true,
                        ..attn_protocol::ChatProvidersResultMessage::new()
                    })
                });
                daemon.on("harness_models", |r: &Request| {
                    let model = |provider: &str, id: &str, name: &str, default: Option<&str>| {
                        HarnessModel {
                            harness: "opencode".into(),
                            provider: provider.into(),
                            id: format!("{provider}/{id}"),
                            tier_name: Some(id.into()),
                            name: name.into(),
                            access: attn_protocol::ModelCapabilitySupport::Unknown,
                            effort_support: attn_protocol::ModelCapabilitySupport::Supported,
                            effort_levels: ["low", "medium", "high", "max"]
                                .map(String::from)
                                .to_vec(),
                            default_effort: default.map(str::to_owned),
                            tier_source: attn_protocol::ModelTierSource::None,
                            ..HarnessModel::default()
                        }
                    };
                    message(HarnessModelsResultMessage {
                        request_id: r["request_id"].as_str().unwrap_or_default().into(),
                        success: true,
                        models: vec![
                            model("claude", "opus", "Opus 5.5", Some("high")),
                            model("claude", "sonnet", "Sonnet 5.5", Some("medium")),
                            model("claude", "haiku", "Haiku 5.5", None),
                            model("openai", "gpt-5.5", "GPT-5.5", Some("medium")),
                            model("openai", "gpt-5.5-mini", "GPT-5.5 mini", Some("low")),
                        ],
                        ..HarnessModelsResultMessage::new()
                    })
                });
            });
        click(&mut world, Target::key("tile.c.chat.composer"));
        if state != "closed" {
            let chord = rune::Chord::parse("mod+shift+m").expect("the model chord parses");
            world.gesture(|app| app.key(attn_testkit::key_event(&chord)));
            world.settle();
        }
        if matches!(state, "models" | "effort") {
            tap(&mut world, Key::Down);
        }
        if state == "effort" {
            tap(&mut world, Key::Right);
        }
        if state == "search" {
            world.gesture(|app| app.type_text("5.5"));
        }
        if state == "setup" {
            let chord = rune::Chord::parse("mod+down").expect("the source chord parses");
            for _ in 0..2 {
                world.gesture(|app| app.key(attn_testkit::key_event(&chord)));
                world.settle();
            }
        }
        snap(&mut world, &name, dark);
    }
}

fn attnx_answers(daemon: &Daemon, dark: bool, signed_in: bool) {
    let mut list = attn_testkit::built_in_harnesses();
    list.push(attn_protocol::Harness {
        id: "attnx".into(),
        name: "Attnx".into(),
        chat: Some(attn_protocol::HarnessAdapter {
            installation: attn_protocol::HarnessInstallation::Installed,
            offered: true,
            options: attn_protocol::HarnessOptions {
                discovery: true,
                model_pin: true,
                effort_pin: true,
                ..attn_protocol::HarnessOptions::default()
            },
            ..attn_protocol::HarnessAdapter::default()
        }),
        ..Default::default()
    });
    daemon.set_harnesses(list);
    serve_marks(daemon);
    let theme = if dark { "dark" } else { "light" };
    let kept = std::sync::Mutex::new(serde_json::Map::from_iter([("theme".into(), theme.into())]));
    daemon.on("set_setting", move |asked| {
        let mut kept = kept.lock().unwrap();
        kept.insert(
            asked["key"].as_str().unwrap().to_owned(),
            asked["value"].clone(),
        );
        json!({"event": "settings_updated", "request_id": asked["request_id"], "success": true,
               "profile_id": asked["profile_id"], "changed_key": asked["key"], "settings": *kept})
    });
    daemon.on("chat_providers", move |_| {
        let connection = |id: &str, name: &str, paid: &str, title: &str, short: &str| {
            let plan = id == "openai" && signed_in;
            attn_protocol::ChatConnection {
                id: id.into(),
                name: name.into(),
                state: "connected".into(),
                serves: vec![id.into()],
                payer: Some(paid.into()),
                payers: Some(vec![attn_protocol::ChatPayer {
                    serves: id.into(),
                    name: title.into(),
                    label: paid.into(),
                    short: short.into(),
                    per_token: !plan && id != "opencode-go",
                    detail: None,
                }]),
                logo: match id {
                    "openai" => Some("mark-openai".into()),
                    "anthropic" => Some("mark-claude".into()),
                    _ => None,
                },
                key_set: Some(true),
                key_setting: Some(format!("attnx.{}_key", id.trim_end_matches("-go"))),
                key_page: Some("https://example.test/keys".into()),
                console: Some(format!("{name} Console")),
                usage_page: id
                    .starts_with("opencode")
                    .then(|| "https://example.test/usage".into()),
                sign_in_name: (id == "openai").then(|| "ChatGPT".into()),
                sign_in: (id == "openai")
                    .then(|| "terminal".into())
                    .into_iter()
                    .collect(),
                can_sign_out: plan.then_some(true),
                account: plan.then(|| "ada@example.com".into()),
                model_group: match id {
                    "openai" => Some("GPT models".into()),
                    "anthropic" => Some("Claude models".into()),
                    _ => None,
                },
                ..attn_protocol::ChatConnection::default()
            }
        };
        let mut go = connection(
            "opencode-go",
            "OpenCode Go",
            "OpenCode Go",
            "OpenCode Go",
            "included",
        );
        go.console = Some("OpenCode Console".into());
        if signed_in {
            go.limits = Some(vec![attn_protocol::ChatLimit {
                name: "weekly".into(),
                percent: 14,
                resets_at: 4_102_444_800,
                minutes: Some(10_080),
                serves: vec!["opencode-go".into()],
            }]);
        } else {
            go.state = "unsubscribed".into();
            go.payer = None;
            go.payers = None;
            go.message = Some("This OpenCode key has no Go subscription.".into());
        }
        let openai = if signed_in {
            "ChatGPT"
        } else {
            "ChatGPT (API)"
        };
        message(attn_protocol::ChatProvidersResultMessage {
            agent: "attnx".into(),
            provider: Some(attn_protocol::ChatProvider {
                id: "attnx".into(),
                name: "Attnx".into(),
                kind: "attnx".into(),
                status: attn_protocol::ChatProviderStatus::Ready,
                version: Some("0.1.7".into()),
                connections: Some(vec![
                    connection("openai", "OpenAI", openai, openai, openai),
                    connection(
                        "anthropic",
                        "Anthropic",
                        "Anthropic key",
                        "Your Anthropic key",
                        "key",
                    ),
                    go,
                    connection("opencode", "OpenCode", "OpenCode", "OpenCode", "balance"),
                ]),
                ..attn_protocol::ChatProvider::default()
            }),
            success: true,
            ..attn_protocol::ChatProvidersResultMessage::new()
        })
    });
    daemon.on("harness_models", |r: &Request| {
        let model = |provider: &str, id: &str, name: &str, input: f64, output: f64| HarnessModel {
            harness: "attnx".into(),
            provider: provider.into(),
            id: format!("{provider}/{id}"),
            name: name.into(),
            access: attn_protocol::ModelCapabilitySupport::Supported,
            effort_support: attn_protocol::ModelCapabilitySupport::Supported,
            effort_levels: ["low", "medium", "high"].map(String::from).to_vec(),
            default_effort: Some("high".into()),
            tier_source: attn_protocol::ModelTierSource::None,
            price: Some(attn_protocol::ModelPrice { input, output }),
            ..HarnessModel::default()
        };
        message(HarnessModelsResultMessage {
            request_id: r["request_id"].as_str().unwrap_or_default().into(),
            success: true,
            models: vec![
                model("openai", "gpt-6.3-astra", "GPT-6.3-Astra", 2.0, 12.0),
                model("openai", "gpt-6.2-sol", "GPT-6.2 Sol", 1.25, 10.0),
                model("anthropic", "claude-opus-5-6", "Claude Opus 5.6", 5.0, 25.0),
                model(
                    "opencode-go",
                    "deepseek-v4.1-flash",
                    "DeepSeek V4.1 Flash",
                    0.3,
                    1.2,
                ),
                model(
                    "opencode",
                    "deepseek-v4.1-flash",
                    "DeepSeek V4.1 Flash",
                    0.3,
                    1.2,
                ),
            ],
            ..HarnessModelsResultMessage::new()
        })
    });
}

fn chat_attnx(dark: bool) {
    let rows = json!([
        {"_tag": "user", "id": "u1", "entry": 1, "text": "The parser drops the last token of a file with no trailing newline. Can you fix it?"},
        {"_tag": "assistant", "id": "a1", "entry": 2, "text": CHAT_ANSWER},
        {"_tag": "notice", "id": "n1", "entry": 3, "event": "model",
         "text": "Ada switched to Attnx · openai/gpt-6.3-astra · high"},
    ]);
    for (name, signed_in) in [("chat-attnx", true), ("chat-attnx-api", false)] {
        let mut state = chat_state("idle");
        state["model"] =
            json!({"harness": "attnx", "model": "openai/gpt-6.3-astra", "effort": "high"});
        let mut world = chat_beside_answering(
            dark,
            chat_timeline(rows.clone(), state),
            json!([]),
            |daemon| attnx_answers(daemon, dark, signed_in),
        );
        click(&mut world, Target::key("tile.c.chat.composer"));
        let press = |world: &mut World, keys: &str| {
            let chord = rune::Chord::parse(keys).expect("the chord parses");
            world.gesture(|app| app.key(attn_testkit::key_event(&chord)));
            world.settle();
        };
        press(&mut world, "mod+shift+m");
        press(&mut world, "escape");
        snap(&mut world, name, dark);
        if signed_in {
            press(&mut world, "shift+tab");
            press(&mut world, "space");
            snap(&mut world, "chat-attnx-taken", dark);
        }
        press(&mut world, "mod+shift+m");
        snap(&mut world, &format!("{name}-models"), dark);
        for id in ["opencode-go", "opencode"] {
            let row = format!("settings.route-picker.provider.{id}");
            click(&mut world, Target::key(&row));
            snap(&mut world, &format!("{name}-{id}"), dark);
        }
        click(
            &mut world,
            Target::key("settings.route-picker.provider.openai"),
        );
        press(&mut world, "mod+e");
        snap(&mut world, &format!("{name}-connection"), dark);
        if signed_in {
            click(
                &mut world,
                Target::key("settings.route-picker.connection.sign-out"),
            );
            snap(&mut world, "chat-attnx-sign-out", dark);
        }
    }
}

fn chat_attnx_full(dark: bool) {
    let rows = json!([
        {"_tag": "user", "id": "u1", "entry": 1, "text": "The parser drops the last token of a file with no trailing newline. Can you fix it?"},
        {"_tag": "notice", "id": "n1", "entry": 2, "event": "model",
         "text": "Ada switched to Attnx · openai/gpt-6.3-astra · high"},
    ]);
    let mut state = chat_state("working");
    state["model"] = json!({"harness": "attnx", "model": "openai/gpt-6.3-astra", "effort": "high"});
    state["inbox"] = json!([{"input": "i1", "text": "then run clippy", "steer": false}]);
    let load = chat_timeline(rows, state);
    let mut world = chat_beside_answering(dark, load, json!([]), |daemon| {
        attnx_answers(daemon, dark, true)
    });
    click(&mut world, Target::key("tile.c.chat.composer"));
    world.gesture(|app| app.type_text("Add a test for an empty file"));
    for keys in ["mod+s", "mod+shift+m", "escape"] {
        let chord = rune::Chord::parse(keys).expect("the chord parses");
        world.gesture(|app| app.key(attn_testkit::key_event(&chord)));
        world.settle();
    }
    snap(&mut world, "chat-attnx-full", dark);
}

fn settings_chat_attnx(dark: bool) {
    for (name, signed_in) in [("settings-attnx", true), ("settings-attnx-api", false)] {
        let mut world = settings_world(
            dark,
            "chat",
            "",
            &[
                ("chat_agents_enabled", "true"),
                ("new_chat_harness", "attnx"),
                ("new_chat_model", "openai/gpt-6.3-astra"),
                ("new_chat_effort", "high"),
            ],
            |_| {},
            |daemon| attnx_answers(daemon, dark, signed_in),
        );
        snap(&mut world, name, dark);
    }
}

const CHAT_TURNS: [(&str, &str, &str); 5] = [
    (
        "The importer drops rows when a quoted field has a newline in it. Can you find out why?",
        "Read 6 files, ran 2 commands",
        "`split_rows` cuts at every newline before anything looks at quotes. Teach it about quotes, or replace it with the `csv` crate.",
    ),
    (
        "Teach split_rows about quotes.",
        "Edited 3 files, ran 5 commands",
        "Done. `split_rows` now tracks quotes. The import benchmark is 40% slower.",
    ),
    (
        "That's too slow. Can you make it faster?",
        "Edited 1 file, ran 9 commands",
        "Still 19% slower. The faster version needs an `unsafe` block.",
    ),
    (
        "Run the old fixtures against it too.",
        "Ran 4 commands",
        "Two fail: both have a Windows line ending inside quotes.",
    ),
    (
        "Use the csv crate instead.",
        "Edited 4 files, ran 6 commands",
        "The importer now uses the `csv` crate. All fixtures pass, and it is 8% faster.",
    ),
];

fn chat_turns(turns: std::ops::Range<usize>) -> Vec<Value> {
    turns
        .flat_map(|i| {
            let (said, did, answer) = CHAT_TURNS[i];
            let entry = (i * 3 + 1) as i64;
            [
                json!({"_tag": "user", "id": format!("u{i}"), "entry": entry, "text": said}),
                json!({"_tag": "work", "id": format!("w{i}"), "from": entry + 1, "to": entry + 1,
                       "summary": did, "calls": {"edit": i, "execute": i + 1}, "files": i, "ms": 16000}),
                json!({"_tag": "assistant", "id": format!("a{i}"), "entry": entry + 2, "text": answer}),
            ]
        })
        .collect()
}

const CHAT_SUMMARY: &str = "- You asked why the importer drops rows. `split_rows` cuts at every newline before anything looks at quotes.
- I taught `split_rows` about quotes. The import benchmark got 40% slower, and a faster version needs an `unsafe` block.
- Two of the old fixtures fail: both have a Windows line ending inside quotes.";

/// The place that each of [`CHAT_TURNS`] follows.
const CHAT_AFTER: [i64; 5] = [0, 1, 4, 4, 1];

fn chat_tree_places() -> Value {
    let lines = [(0, 0), (212, 31), (48, 19), (0, 0), (87, 262)];
    let places: Vec<Value> = (0..CHAT_TURNS.len())
        .map(|i| {
            let mut place = json!({"entry": i * 3 + 1, "after": CHAT_AFTER[i], "said": CHAT_TURNS[i].0,
                                   "added": lines[i].0, "removed": lines[i].1, "goes_on": i != 3});
            if i == 3 {
                place["why_not"] =
                    json!("Codex no longer holds this branch, so you can only read it.");
            }
            place
        })
        .collect();
    json!({"places": places})
}

fn chat_rows_at(place: i64) -> Vec<Value> {
    let mut turns = Vec::new();
    let mut at = place;
    while at > 0 {
        let turn = ((at - 1) / 3) as usize;
        turns.push(turn);
        at = CHAT_AFTER[turn];
    }
    let mut rows: Vec<Value> = (turns.into_iter().rev())
        .flat_map(|turn| chat_turns(turn..turn + 1))
        .collect();
    for row in rows.iter_mut().filter(|row| row["_tag"] == "user") {
        match row["entry"].as_i64() {
            Some(4 | 13) => row["versions"] = json!([4, 13]),
            Some(7 | 10) => row["versions"] = json!([7, 10]),
            _ => {}
        }
        if row["entry"] == 13 {
            row["restored"] = json!({"changes": 49, "after": 4});
            row["note"] = json!(CHAT_SUMMARY);
        }
    }
    rows
}

fn chat_tree_files() -> Value {
    let folders = ["src/import", "src/import/csv", "tests/fixtures", "docs", ""];
    let files: Vec<Value> = (0..49)
        .map(|n| {
            let folder = folders[n % folders.len()];
            let slash = if folder.is_empty() { "" } else { "/" };
            let mut file = json!({"path": format!("{folder}{slash}part_{n:02}.rs"),
                                  "added": n * 7 % 90, "removed": n * 13 % 140});
            if n % 11 == 0 {
                file["how"] = json!(if n % 2 == 0 {
                    "goes_away"
                } else {
                    "comes_back"
                });
            }
            file
        })
        .collect();
    json!({"changes": 49, "added": 1323, "removed": 3464, "left_out": 0, "files": files, "commits": 2})
}

/// A chat with three branches, alone in a window that leaves it `width` points.
fn chat_with_tree(dark: bool, width: f32, status: &str) -> World {
    let mut state = initial(dark, pane("c"), vec![]);
    let chat = Session {
        agent: "codex".into(),
        label: "Chat about the importer".into(),
        branch: Some("importer".into()),
        failure: (status == "failed").then_some(attn_protocol::ChatFailureKind::Overloaded),
        ..session("chat", "idle")
    };
    state.sessions.get_or_insert_default().push(chat);
    if let Some(desktop) = state.desktops.as_mut().and_then(|d| d.first_mut()) {
        desktop.tree_json = pane("c").to_string();
        desktop.panes = vec![DesktopPane {
            desktop_id: DESKTOP.into(),
            pane_id: "c".into(),
            session_id: attn_protocol::SessionID::new("chat"),
            title: "Chat about the importer".into(),
            kind: attn_protocol::LayoutPaneKind::Chat,
            ..DesktopPane::default()
        }];
        desktop.active_pane_id = "c".into();
    }
    let daemon = scripted().state(state);
    daemon.on_page("chat_tree", |_| chat_tree_places());
    daemon.on_page(
        "chat_rows",
        |asked| json!({"rows": chat_rows_at(asked["place"].as_i64().unwrap_or(13))}),
    );
    daemon.on_page("chat_point_files", |_| chat_tree_files());
    daemon.on_page(
        "chat_file_diff",
        |_| json!({"patch": "@@ -12,3 +12,4 @@ fn split_rows(text: &str) {\n-    text.lines()\n+    let mut quoted = false;\n+    text.split(move |c| ends_row(c, &mut quoted))\n }"}),
    );
    daemon.on(
        "chat_note",
        |_| json!({"event": "chat_result", "success": true, "note": CHAT_SUMMARY}),
    );
    let mut world = World::start_sized(daemon, (width + CHAT_BESIDE_ITSELF, 820.0));
    world.open_desktop();
    let watched = world.daemon.sent_of("chat_watch");
    let courier = watched[0]["courier"]
        .as_str()
        .expect("a courier")
        .to_owned();
    let mut rows = chat_rows_at(13);
    if status == "failed" {
        rows.push(
            json!({"_tag": "end", "id": "e1", "entry": 16, "outcome": "failed",
                   "failure": {"kind": "overloaded", "text": "", "details": "HTTP 529: overloaded_error", "steps": []}}),
        );
    }
    let mut chat = chat_state(if status == "failed" { "idle" } else { status });
    chat["model"]["harness"] = json!("codex");
    chat["place"] = json!(13);
    chat["branches"] = json!(3);
    chat["writesNotes"] = json!(true);
    let load = chat_timeline(json!(rows), chat);
    world.daemon.deliver(&courier, 1, true, &load);
    world.settle();
    world
}

/// What a window holds beside its only tile: the sidebar and the edges around the tile.
const CHAT_BESIDE_ITSELF: f32 = 240.0;

fn chat_tree(dark: bool) {
    for width in [1100, 500] {
        let at = |status: &str| chat_with_tree(dark, width as f32, status);
        let looks = |world: &mut World, place: i64| {
            if world
                .screen()
                .find(Target::key("tile.c.chat.tree"))
                .is_none()
            {
                click(world, Target::key("tile.c.chat.tree.open"));
            }
            click(world, Target::key(format!("tile.c.chat.tree.{place}")));
        };
        let mut world = at("idle");
        snap(&mut world, &format!("chat-tree-latest-{width}"), dark);
        click(&mut world, Target::key("tile.c.chat.tree.open"));
        snap(&mut world, &format!("chat-tree-open-{width}"), dark);
        looks(&mut world, 7);
        snap(&mut world, &format!("chat-tree-looking-{width}"), dark);
        click(&mut world, Target::key("tile.c.chat.place.files.view"));
        snap(&mut world, &format!("chat-tree-files-{width}"), dark);
        click(&mut world, Target::key("chat.sheet.folder.src/import"));
        click(
            &mut world,
            Target::key("chat.sheet.file.src/import/part_05.rs"),
        );
        snap(&mut world, &format!("chat-tree-file-{width}"), dark);
        click(&mut world, Target::key("chat.sheet.restore"));
        click(&mut world, Target::key("tile.c.chat.place.summary.ask"));
        snap(&mut world, &format!("chat-tree-carries-{width}"), dark);
        click(&mut world, Target::key("tile.c.chat.place.summary.edit"));
        snap(&mut world, &format!("chat-tree-summary-{width}"), dark);

        let mut world = at("idle");
        looks(&mut world, 10);
        snap(&mut world, &format!("chat-tree-only-read-{width}"), dark);

        let mut world = at("idle");
        click(&mut world, Target::key("tile.c.chat.version.before.13"));
        click(&mut world, Target::key("tile.c.chat.edit.4"));
        snap(&mut world, &format!("chat-tree-edit-{width}"), dark);

        let mut world = at("working");
        looks(&mut world, 7);
        snap(&mut world, &format!("chat-tree-working-{width}"), dark);

        let mut world = at("failed");
        snap(&mut world, &format!("chat-tree-failed-{width}"), dark);
        looks(&mut world, 7);
        snap(
            &mut world,
            &format!("chat-tree-failed-looking-{width}"),
            dark,
        );
    }
}

fn chat_tile_signed_out(dark: bool) {
    let rows = json!([
        {"_tag": "user", "id": "u1", "entry": 1, "text": "The parser drops the last token of a file with no trailing newline. Can you fix it?"},
        {"_tag": "end", "id": "e1", "entry": 2, "outcome": "failed",
         "failure": {"kind": "signed_out", "text": "The agent is signed out.", "details": "Not logged in · Please run /login", "steps": ["sign_in"]}},
    ]);
    let state = chat_state("idle");
    let mut world = chat_beside_answering(dark, chat_timeline(rows, state), json!([]), |daemon| {
        offer_opencode(daemon);
        serve_marks(daemon);
        daemon.on("chat_providers", |_| {
            message(attn_protocol::ChatProvidersResultMessage {
                agent: "opencode".into(),
                provider: Some(attn_protocol::ChatProvider {
                    logo: Some("mark-claude".into()),
                    id: "claude".into(),
                    name: "Claude".into(),
                    kind: "claude".into(),
                    status: attn_protocol::ChatProviderStatus::SignedOut,
                    sign_in: vec!["terminal".into()],
                    ..attn_protocol::ChatProvider::default()
                }),
                success: true,
                ..attn_protocol::ChatProvidersResultMessage::new()
            })
        });
    });
    world.gesture(|app| app.type_text("Thanks, and the lexer?"));
    world.settle();
    snap(&mut world, "chat-tile-signed-out", dark);
}

fn chat_setup(dark: bool) {
    let steps = [
        "sign-in",
        "download",
        "downloading",
        "terminal",
        "checking",
        "done",
    ];
    for step in steps {
        let name = format!("picker-setup-{step}");
        if !drawing(&name) {
            continue;
        }
        let rows = json!([
            {"_tag": "user", "id": "u1", "entry": 1, "text": "Summarise the open pull requests."},
        ]);
        let mut chat = chat_state("idle");
        chat["model"] = json!({"harness": "opencode", "model": "claude/opus"});
        let mut world =
            chat_beside_answering(dark, chat_timeline(rows, chat), json!([]), |daemon| {
                setup_answers(daemon, step)
            });
        click(&mut world, Target::key("tile.c.chat.composer"));
        world.gesture(|app| app.type_text("And the lexer?"));
        world.settle();
        tap(&mut world, Key::Enter);
        if !matches!(step, "sign-in" | "download") {
            tap(&mut world, Key::Enter);
        }
        match step {
            "terminal" => sign_in_shell(&mut world, ""),
            "checking" => sign_in_shell(
                &mut world,
                "4/0AVG7fiQ\r\nSigned in as me@example.com\r\n\x1b]133;D;0\x07\x1b]133;A\x07$ ",
            ),
            _ => {}
        }
        snap(&mut world, &name, dark);
    }
}

fn offer_opencode(daemon: &Daemon) {
    let mut list = attn_testkit::built_in_harnesses();
    list.push(attn_protocol::Harness {
        id: "opencode".into(),
        name: "OpenCode".into(),
        chat: Some(attn_protocol::HarnessAdapter {
            installation: attn_protocol::HarnessInstallation::Installed,
            offered: true,
            options: attn_protocol::HarnessOptions {
                discovery: true,
                model_pin: true,
                effort_pin: true,
                ..attn_protocol::HarnessOptions::default()
            },
            ..attn_protocol::HarnessAdapter::default()
        }),
        ..Default::default()
    });
    daemon.set_harnesses(list);
}

fn setup_answers(daemon: &Daemon, step: &'static str) {
    offer_opencode(daemon);
    serve_marks(daemon);
    let claude = |status: &str| {
        let listed = attn_protocol::ChatProvider {
            id: "claude".into(),
            name: "Claude".into(),
            kind: "claude".into(),
            status: attn_protocol::ChatProviderStatus::from_wire(status),
            logo: Some("mark-claude".into()),
            can_install: Some(true),
            sign_in: vec!["terminal".into()],
            ..attn_protocol::ChatProvider::default()
        };
        attn_testkit::Answer::Reply(message(attn_protocol::ChatProvidersResultMessage {
            agent: "opencode".into(),
            provider: Some(listed),
            success: true,
            ..attn_protocol::ChatProvidersResultMessage::new()
        }))
    };
    let first = if matches!(step, "download" | "downloading") {
        "not_installed"
    } else {
        "signed_out"
    };
    daemon.answer_in_turn("chat_providers", [claude(first), claude("ready")]);
    daemon.on("harness_models", |r: &Request| {
        let model = |id: &str, name: &str, default: Option<&str>| HarnessModel {
            harness: "opencode".into(),
            provider: "claude".into(),
            id: format!("claude/{id}"),
            tier_name: Some(id.into()),
            name: name.into(),
            access: attn_protocol::ModelCapabilitySupport::Unknown,
            effort_support: attn_protocol::ModelCapabilitySupport::Supported,
            effort_levels: ["low", "medium", "high", "max"].map(String::from).to_vec(),
            default_effort: default.map(str::to_owned),
            tier_source: attn_protocol::ModelTierSource::None,
            ..HarnessModel::default()
        };
        message(HarnessModelsResultMessage {
            request_id: r["request_id"].as_str().unwrap_or_default().into(),
            success: true,
            models: vec![
                model("opus", "Opus 5.5", Some("high")),
                model("sonnet", "Sonnet 5.5", Some("medium")),
                model("haiku", "Haiku 5.5", None),
            ],
            ..HarnessModelsResultMessage::new()
        })
    });
    let sign_in = move |phase: &str| {
        message(attn_protocol::ChatSignInResultMessage {
            sign_in: Some(attn_protocol::ChatSignIn {
                provider: "claude".into(),
                flow: "flow-1".into(),
                phase: attn_protocol::ChatSignInPhase::from_wire(phase),
                command: (phase == "waiting")
                    .then(|| vec!["claude".into(), "auth".into(), "login".into()]),
                message: (phase == "succeeded").then(|| "me@example.com".into()),
                ..Default::default()
            }),
            success: true,
            ..attn_protocol::ChatSignInResultMessage::new()
        })
    };
    let first = if step == "done" {
        "succeeded"
    } else {
        "waiting"
    };
    daemon.on("chat_sign_in", move |_| sign_in(first));
    daemon.answer_in_turn("chat_install", [attn_testkit::Answer::Hold]);
    daemon.on("attach_session", |r: &Request| {
        message(attn_protocol::AttachResultMessage {
            id: attn_protocol::TerminalID::new(r["id"].as_str().unwrap_or_default()),
            success: true,
            running: Some(true),
            ..attn_protocol::AttachResultMessage::new()
        })
    });
}

fn sign_in_shell(world: &mut World, after: &str) {
    world.daemon.emit(attn_protocol::SessionRegisteredMessage {
        session: Session {
            id: attn_protocol::SessionID::new("sess-sign-in"),
            label: "sess-sign-in".into(),
            agent: "shell".into(),
            state: attn_protocol::SessionState::Idle,
            directory: "/home/me".into(),
            profile_id: ProfileID::new(PROFILE),
            ..Session::default()
        },
        ..attn_protocol::SessionRegisteredMessage::new()
    });
    world
        .daemon
        .emit(attn_protocol::TerminalBindingsUpdatedMessage {
            terminal_bindings: vec![TerminalBinding {
                ask_id: None,
                move_check: None,
                chat_sign_in: Some(attn_protocol::ChatSignInPlace {
                    agent: "opencode".into(),
                }),
                session_id: attn_protocol::SessionID::new("sess-sign-in"),
                terminal_id: attn_protocol::TerminalID::new("rt-sign"),
            }],
            ..attn_protocol::TerminalBindingsUpdatedMessage::new()
        });
    world.settle();
    write_to(
        world,
        "rt-sign",
        &format!(
            "\x1b]133;A\x07$ \x1b]133;B\x07claude auth login\r\n\x1b]133;C;cmdline_url=claude%20auth%20login\x07Opening the sign-in page in your browser…\r\n\r\nIf it does not open, visit:\r\nhttps://claude.ai/oauth/authorize?code=true&client_id=9d1c250a\r\n\r\nPaste code here if prompted > {after}"
        ),
    );
}

fn chat_asking(
    id: &str,
    entry: i64,
    (kind, name): (&str, &str),
    subject: &str,
    asks: &str,
    why: &str,
) -> Value {
    json!({"_tag": "call", "id": id, "entry": entry, "kind": kind, "name": name, "subject": subject,
           "summary": asks, "status": "running", "approval": {"state": "waiting", "reason": why}})
}

fn chat_approval(dark: bool, name: &str, rows: Value, typed: Option<&str>) {
    let mut world = chat_beside(dark, chat_timeline(rows, chat_state("working")), json!([]));
    if let Some(typed) = typed {
        world.gesture(|app| app.type_text(typed));
        world.settle();
    }
    snap(&mut world, name, dark);
}

fn chat_approval_one(dark: bool) {
    let rows = json!([
        {"_tag": "user", "id": "u1", "entry": 1, "text": "The Forgejo runner on savannah keeps failing to register. Rotate its token and roll it out."},
        {"_tag": "assistant", "id": "a1", "entry": 2, "text": "On it. I'll make a new token, put it in Vault, and apply it with the forgejo playbook in victor-cloud."},
        chat_call("c3", "read", "Read", "roles/forgejo/tasks/runner.yml", "done"),
        chat_call("c4", "execute", "Bash", "vault kv put secret/forgejo/runner token=…", "done"),
        chat_asking("c5", 5, ("execute", "Bash"), "ansible-playbook -i inventory/savannah.yml playbooks/forgejo.yml --tags runner-token", "Run ansible-playbook on savannah?", "Your auto mode rule: ansible-playbook writes to clusters/savannah/**/externalsecret*.yaml need explicit confirmation. This run writes clusters/savannah/forgejo/externalsecret-runner.yaml."),
    ]);
    chat_approval(dark, "chat-approval-one", rows, None);
}

fn chat_approval_two(dark: bool) {
    let mut edit = chat_asking(
        "c4",
        4,
        ("edit", "Edit"),
        "~/projects/victor/victor-cloud/roles/truenas/defaults/main.yml",
        "Edit a file outside the chat's folder?",
        "The file is outside the chat's folder.",
    );
    edit["diff"] =
        json!({"added": 1, "removed": 1, "patch": "- zfs_arc_max_gb: 0\n+ zfs_arc_max_gb: 12"});
    let rows = json!([
        {"_tag": "user", "id": "u1", "entry": 1, "text": "ZFS on truenas is eating all the RAM again. Find a sane ARC limit and set it in victor-cloud."},
        {"_tag": "assistant", "id": "a1", "entry": 2, "text": "Reading up on ARC limits for a 32 GB box, and checking the truenas role."},
        chat_asking("c3", 3, ("fetch", "WebFetch"), "https://forum.zfs-tuning.example/t/arc-max-on-a-32-gb-nas/2231", "Read a page on forum.zfs-tuning.example?", "A site this chat has not used before, and Claude Code's check could not decide on it."),
        edit,
    ]);
    chat_approval(dark, "chat-approval-two", rows, None);
}

fn chat_approval_refused(dark: bool) {
    let mut push = chat_call("c4", "execute", "Bash", "git push origin main", "failed");
    push["entry"] = json!(4);
    push["approval"] =
        json!({"state": "refused", "choice": "refuse", "words": "Push it to a branch instead"});
    let rows = json!([
        {"_tag": "user", "id": "u1", "entry": 1, "text": "Note in my CLAUDE.md that oma's ssh-agent is empty after a reboot, and push it."},
        chat_call("c2", "edit", "Edit", "claude/CLAUDE.md", "done"),
        chat_call("c3", "execute", "Bash", "git commit -m \"Note: oma's ssh-agent after a reboot\"", "done"),
        push,
        {"_tag": "assistant", "id": "a1", "entry": 5, "text": "OK, nothing is pushed to main. The commit is on the branch oma-ssh-agent; tell me when you want it merged."},
    ]);
    let mut world = chat_beside(dark, chat_timeline(rows, chat_state("idle")), json!([]));
    snap(&mut world, "chat-approval-refused", dark);
}

fn chat_approval_typing(dark: bool) {
    let mut edit = chat_asking(
        "c2",
        2,
        ("edit", "Edit"),
        "~/projects/victor/shell-config/claude/CLAUDE.md",
        "Edit your CLAUDE.md in shell-config?",
        "The file is outside the chat's folder.",
    );
    edit["diff"] = json!({"added": 1, "removed": 0, "patch": "+ After a reboot oma's ssh-agent is empty: run ssh -t oma ssh-add."});
    let rows = json!([
        {"_tag": "user", "id": "u1", "entry": 1, "text": "Note in my CLAUDE.md that oma's ssh-agent is empty after a reboot, and push it."},
        edit,
    ]);
    chat_approval(
        dark,
        "chat-approval-typing",
        rows,
        Some("Actually, put it in the oma section, not at the end"),
    );
}

fn chat_approval_lasting(dark: bool) {
    let mut fetch = chat_asking(
        "c3",
        3,
        ("fetch", "WebFetch"),
        "https://forum.zfs-tuning.example/t/arc-max-on-a-32-gb-nas/2231",
        "Read a page on forum.zfs-tuning.example?",
        "A site this chat has not used before, and Claude Code's check could not decide on it.",
    );
    fetch["approval"]["commands"] = json!([["forum.zfs-tuning.example"]]);
    fetch["approval"]["choices"] = json!([[0]]);
    fetch["approval"]["pick"] = json!(0);
    let rows = json!([
        {"_tag": "user", "id": "u1", "entry": 1, "text": "ZFS on truenas is eating all the RAM again. Find a sane ARC limit and set it in victor-cloud."},
        {"_tag": "assistant", "id": "a1", "entry": 2, "text": "Reading up on ARC limits for a 32 GB box, and checking the truenas role."},
        fetch,
    ]);
    chat_approval(dark, "chat-approval-lasting", rows, None);
}

fn chat_approval_pattern(dark: bool) {
    let mut push = chat_asking(
        "c3",
        3,
        ("execute", "Bash"),
        "git push origin oma-ssh-agent",
        "Run git push origin oma-ssh-agent?",
        "",
    );
    push["approval"] = json!({"state": "waiting", "command": "git push origin oma-ssh-agent",
        "commands": [["git", "push", "origin", "oma-ssh-agent"]],
        "choices": [[0], [4], [3], [2], [1]], "pick": 3});
    let rows = json!([
        {"_tag": "user", "id": "u1", "entry": 1, "text": "Note in my CLAUDE.md that oma's ssh-agent is empty after a reboot, and push the branch."},
        chat_call("c2", "edit", "Edit", "claude/CLAUDE.md", "done"),
        push,
    ]);
    let mut world = chat_beside(dark, chat_timeline(rows, chat_state("working")), json!([]));
    world.gesture(|app| {
        app.key(rune::KeyEvent {
            key: rune::Key::Left,
            mods: rune::Mods::default(),
        })
    });
    world.settle();
    snap(&mut world, "chat-approval-pattern", dark);
}

fn approval_rule(id: &str, pattern: &str, scope: &str, made_in: &str) -> Value {
    json!({"id": id, "tool": "Bash", "pattern": pattern, "scope": scope,
           "made_in": made_in, "made_at": "2026-12-20T10:14:00Z"})
}

fn answering_rules(daemon: &Daemon, rules: Value) {
    daemon.on("approval_rules", move |r: &Request| {
        json!({"event": "chat_result", "request_id": r["request_id"], "success": true, "rules": rules})
    });
}

fn chat_approval_in_force(dark: bool) {
    let mut push = chat_call(
        "c3",
        "execute",
        "Bash",
        "git push origin oma-ssh-agent",
        "done",
    );
    push["approval"] = json!({"state": "allowed", "choice": "session",
        "rule": approval_rule("rule-1", "git push origin *", "session", "chat")});
    let rows = json!([
        {"_tag": "user", "id": "u1", "entry": 1, "text": "Note in my CLAUDE.md that oma's ssh-agent is empty after a reboot, and push the branch."},
        chat_call("c2", "edit", "Edit", "claude/CLAUDE.md", "done"),
        push,
        {"_tag": "assistant", "id": "a1", "entry": 4, "text": "Pushed to oma-ssh-agent. Further pushes to origin in this chat go without asking."},
    ]);
    let mut world = chat_beside_answering(
        dark,
        chat_timeline(rows, chat_state("idle")),
        json!([]),
        |daemon| {
            answering_rules(
                daemon,
                json!([approval_rule(
                    "rule-1",
                    "git push origin *",
                    "session",
                    "chat"
                )]),
            )
        },
    );
    world.settle();
    snap(&mut world, "chat-approval-in-force", dark);
}

fn chat_tile_working(dark: bool) {
    let mut state = chat_state("working");
    state["since"] = json!(null);
    let mut clears = chat_call("c4", "execute", "bash", "rm -rf target", "done");
    clears["summary"] = json!("Clear the build cache");
    let rows = json!([
        {"_tag": "user", "id": "u1", "entry": 1, "text": "Clean the build and run the suite again."},
        {"_tag": "reasoning", "id": "r1", "text": "The cache holds stale artifacts from the old parser."},
        clears,
        chat_call("c5", "execute", "bash", "cargo test --workspace", "running"),
        {"_tag": "assistant", "id": "a1", "text": "The cache is clear, so the suite runs on a fresh build", "streaming": true},
    ]);
    let mut world = chat_beside(dark, chat_timeline(rows, state), json!([]));
    snap(&mut world, "chat-tile-working", dark);
}

fn chat_tile_opening(dark: bool) {
    let mut state = initial(dark, pane("c"), vec![]);
    state.sessions.get_or_insert_default().push(Session {
        agent: "opencode".into(),
        ..session("chat", "idle")
    });
    if let Some(desktops) = state.desktops.as_mut() {
        desktops[0].panes.push(DesktopPane {
            desktop_id: DESKTOP.into(),
            pane_id: "c".into(),
            session_id: attn_protocol::SessionID::new("chat"),
            kind: attn_protocol::LayoutPaneKind::Chat,
            ..DesktopPane::default()
        });
    }
    let mut world = start(scripted().state(state));
    snap(&mut world, "chat-tile-opening", dark);
}

fn markdown_missing(dark: bool) {
    let mut world = document_alone(dark, "/repo/notes.md");
    world.daemon.emit(DesktopTileContentMessage {
        desktop_id: DESKTOP.into(),
        tile_id: "m".into(),
        tile_kind: "markdown".into(),
        path: "/repo/notes.md".into(),
        error: Some("file not found: /repo/notes.md".into()),
        ..DesktopTileContentMessage::new()
    });
    world.settle();
    snap(&mut world, "markdown-missing", dark);
}

fn markdown_selection(dark: bool) {
    let mut world = document_alone(dark, "/repo/plan.md");
    deliver(&mut world, "/repo/plan.md", DOCUMENT, None);
    world.gesture(|app| {
        app.click(Target::key("notebook.tile.m.editor.line.2"));
        app.press("home");
        for _ in 0..6 {
            app.press("shift+right");
        }
    });
    world.settle();
    snap(&mut world, "markdown-selection", dark);
}

const RELEASE_NOTES: &str = "# Release notes

A short document that exercises every block the reader draws.

Colors move into one module, and every view reads them from there.
";

fn annotated_document(dark: bool) -> World {
    let mut tile = document_tile("m", "/repo/release.md");
    tile["tile_session_id"] = json!("s0");
    let mut state = initial(dark, tile, vec![]);
    if let Some(desktops) = state.desktops.as_mut() {
        desktops[0].active_pane_id = "m".into();
    }
    let daemon = scripted().state(state);
    let kept = std::sync::Arc::new(std::sync::Mutex::new((Vec::<Value>::new(), 0_i64)));
    let draft = |(marks, generation): &(Vec<Value>, i64), r: &Request, event: &str| {
        json!({
            "event": event,
            "request_id": r["request_id"],
            "document_uri": r["document_uri"],
            "source_kind": r["source_kind"],
            "success": true,
            "annotations": marks,
            "generation": generation,
        })
    };
    let read = kept.clone();
    daemon.on("markdown_annotations_get", move |r: &Request| {
        draft(&read.lock().unwrap(), r, "markdown_annotations_get_result")
    });
    daemon.on("markdown_annotations_save", move |r: &Request| {
        let mut kept = kept.lock().unwrap();
        for upsert in r["upserts"].as_array().into_iter().flatten() {
            kept.0.retain(|m| m["id"] != upsert["id"]);
            kept.0.push(upsert.clone());
        }
        kept.1 += 1;
        draft(&kept, r, "markdown_annotations_save_result")
    });
    let mut world = start(daemon);
    deliver(&mut world, "/repo/release.md", RELEASE_NOTES, None);
    world
}

fn annotation_selected(dark: bool) -> World {
    let mut world = annotated_document(dark);
    world.gesture(|app| {
        app.click(Target::key("notebook.tile.m.editor.line.2"));
        app.press("home");
        for _ in 0..2 {
            app.press("right");
        }
        for _ in 2..44 {
            app.press("shift+right");
        }
    });
    world.settle();
    world
}

fn annotation_composing(dark: bool) -> World {
    let mut world = annotation_selected(dark);
    click(
        &mut world,
        Target::key("notebook.tile.m.editor.comment-chip"),
    );
    world.gesture(|app| app.type_text("Name the blocks it skips."));
    world.settle();
    world
}

fn annotation_saved(dark: bool) -> World {
    let mut world = annotation_composing(dark);
    world.gesture(|app| {
        app.key(KeyEvent {
            key: Key::Enter,
            mods: Mods {
                ctrl: true,
                ..Mods::default()
            },
        })
    });
    world.advance(std::time::Duration::from_secs(1));
    world.settle();
    world
}

fn annotation_selection(dark: bool) {
    let mut world = annotation_selected(dark);
    snap(&mut world, "annotation-selection", dark);
}

fn annotation_comment(dark: bool) {
    let mut world = annotation_composing(dark);
    snap(&mut world, "annotation-comment", dark);
}

fn annotation_saved_shot(dark: bool) {
    let mut world = annotation_saved(dark);
    snap(&mut world, "annotation-saved", dark);
}

fn annotation_notes(dark: bool) {
    let mut world = annotation_saved(dark);
    click(&mut world, Target::key("tile.m.document.notes"));
    world.settle();
    snap(&mut world, "annotation-notes-list", dark);
}

fn annotation_send_menu(dark: bool) {
    let mut world = annotation_saved(dark);
    world.gesture(|app| app.click(Target::key("tile.m.document.send.menu")));
    world.settle();
    snap(&mut world, "annotation-send-menu", dark);
}

fn request_id(r: &Request) -> String {
    r["request_id"].as_str().unwrap_or_default().into()
}

fn popover_daemon(
    dark: bool,
    edit: impl FnOnce(&mut InitialStateMessage),
    serve: impl FnOnce(&Daemon),
) -> Daemon {
    let mut state = initial(dark, document_tile("m", "/repo/plan.md"), vec![]);
    edit(&mut state);
    let daemon = scripted().state(state);
    daemon
        .on("get_command_usage", |r: &Request| {
            message(GetCommandUsageResultMessage {
                request_id: request_id(r),
                profile_id: ProfileID::new(r["profile_id"].as_str().unwrap_or_default()),
                success: true,
                ..GetCommandUsageResultMessage::new()
            })
        })
        .on("record_command_usage", |r: &Request| {
            message(RecordCommandUsageResultMessage {
                request_id: request_id(r),
                success: true,
                ..RecordCommandUsageResultMessage::new()
            })
        });
    serve(&daemon);
    daemon
}

fn popover_world(
    dark: bool,
    edit: impl FnOnce(&mut InitialStateMessage),
    serve: impl FnOnce(&Daemon),
) -> World {
    let mut world = start(popover_daemon(dark, edit, serve));
    deliver(&mut world, "/repo/plan.md", DOCUMENT, None);
    world
}

fn plain(dark: bool) -> World {
    popover_world(dark, |_| {}, |_| {})
}

fn first_session(state: &mut InitialStateMessage) -> &mut Session {
    &mut state.sessions.as_mut().expect("the tour's sessions")[0]
}

fn snooze_menu(dark: bool) {
    let daemon = popover_daemon(
        dark,
        |state| {
            if let Some(settings) = state.settings.as_mut() {
                settings.insert("queue_mode_enabled".into(), "true".into());
            }
            for (session, opened) in state
                .sessions
                .iter_mut()
                .flatten()
                .zip(["2026-11-12T08:55:00Z", "2026-11-12T07:00:00Z"])
            {
                session.state = attn_protocol::SessionState::WaitingInput;
                session.turn_owed = Some(true);
                session.turn_opened_at = Some(opened.into());
            }
        },
        |_| {},
    );
    let mut world = World::start_sized(daemon, window());
    deliver(&mut world, "/repo/plan.md", DOCUMENT, None);
    let snooze = Target::key("queue-turn.s0.snooze");
    if world.screen().find(snooze.clone()).is_some() {
        click(&mut world, snooze);
    } else {
        press(&mut world, Action::SessionSnooze);
    }
    snap(&mut world, "snooze-menu", dark);
}

fn rename_session(dark: bool) {
    let mut world = plain(dark);
    click(&mut world, Target::key("tile.a.rename"));
    snap(&mut world, "rename-session", dark);
}

fn model_usage(purpose: &str, counts: SessionUsageModel) -> SessionUsageModel {
    SessionUsageModel {
        model: "claude-opus-5".into(),
        purpose: purpose.into(),
        ..counts
    }
}

fn usage() -> SessionUsage {
    SessionUsage {
        total_tokens: 186_197,
        cost_usd: Some(1.2345),
        has_unpriced_usage: true,
        models: vec![
            model_usage(
                "agent",
                SessionUsageModel {
                    input_tokens: 12_345,
                    output_tokens: 6_789,
                    cache_read_tokens: 150_000,
                    cache_write_5m_tokens: 10_000,
                    cache_write_1h_tokens: 5_000,
                    cache_write_unclassified_tokens: 187,
                    total_tokens: 184_321,
                    cost_usd: Some(1.234),
                    has_unpriced_usage: true,
                    unpriced_reason: Some("Cache write duration is unavailable.".into()),
                    ..SessionUsageModel::default()
                },
            ),
            model_usage(
                "guardian",
                SessionUsageModel {
                    input_tokens: 1_746,
                    output_tokens: 130,
                    total_tokens: 1_876,
                    cost_usd: Some(0.0005),
                    ..SessionUsageModel::default()
                },
            ),
        ],
        ..SessionUsage::default()
    }
}

fn session_chain_row(dark: bool) {
    let mut world = plain(dark);
    click(&mut world, Target::key("sidebar.session.s2.chain"));
    snap(&mut world, "session-chain-row", dark);
}

fn session_chain_hover(dark: bool) {
    let mut world = plain(dark);
    for key in [
        "sidebar.session.s2",
        "sidebar.session.s2.chain.popover.agent.0",
    ] {
        world.gesture(|app| {
            let [x, y, w, h] = app.runtime.presented(key).unwrap().0;
            app.move_to((x + w / 2.0, y + h / 2.0));
        });
    }
    snap(&mut world, "session-chain-hover", dark);
}

fn session_pr_details(dark: bool) {
    let pull_request = |number: i64, state: &str, title: &str| SessionPullRequest {
        repository: "github.com/victorarias/attn".into(),
        number,
        url: format!("https://github.com/victorarias/attn/pull/{number}"),
        title: Some(title.into()),
        created_at: "2026-11-12T08:00:00Z".into(),
        state: state.into(),
        ..SessionPullRequest::default()
    };
    let mut world = popover_world(
        dark,
        |state| {
            let session = first_session(state);
            session.pull_requests = Some(vec![
                SessionPullRequest {
                    ci_status: Some("pending".into()),
                    review_status: Some("pending".into()),
                    mergeable_state: Some("clean".into()),
                    status_fetched_at: Some("2026-11-12T08:30:00Z".into()),
                    ..pull_request(
                        812,
                        "open",
                        "Chrome: the overview, the shelf, the peek and the seed chips draw through the blocks",
                    )
                },
                pull_request(790, "merged", "Header pieces measure what they draw"),
            ]);
            session.automation = Some(AutomationProvenance {
                run_id: "run-1".into(),
                definition_id: 1,
                definition_name: "Requested PR review - GPT Sol medium".into(),
                trigger_type: "github_review_requested".into(),
                ..AutomationProvenance::default()
            });
        },
        |_| {},
    );
    world.gesture(|app| app.click(Target::key("tile.a.details")));
    snap(&mut world, "session-pr-details", dark);
}

fn session_chain_tile(dark: bool) {
    let mut world = popover_world(
        dark,
        |state| {
            let sessions = state.sessions.as_mut().expect("the tour's sessions");
            sessions[0].delegation_role = Some(attn_protocol::SessionDelegationRole {
                name: "Orchestrator".into(),
                icon: Some("compass".into()),
                ..Default::default()
            });
            sessions[1].dispatcher_session_id = Some(attn_protocol::SessionID::new("s0"));
            sessions[1].label = "attn--ds-page-blocks-delegation-appearance".into();
            sessions[2].label = "attn--ds-chrome-overview-shelf-peek-seed-chips".into();
            sessions[3].dispatcher_session_id = Some(attn_protocol::SessionID::new("s0"));
        },
        |_| {},
    );
    world.gesture(|app| app.click(Target::key("tile.a.role")));
    snap(&mut world, "session-chain-tile", dark);
}

fn session_chain_closed(dark: bool) {
    let mut world = popover_world(
        dark,
        |state| {
            let sessions = state.sessions.as_mut().expect("the tour's sessions");
            sessions[0].delegation_role = Some(attn_protocol::SessionDelegationRole {
                name: "Orchestrator".into(),
                icon: Some("compass".into()),
                ..Default::default()
            });
            let planner = attn_protocol::ClosedDispatcher {
                entry: attn_protocol::SessionLedgerEntry {
                    id: attn_protocol::SessionID::new("s-planner"),
                    label: "attn--notebook-sync-plan".into(),
                    agent: "claude".into(),
                    directory: "/repo".into(),
                    profile_id: sessions[0].profile_id.clone(),
                    closed_at: Some("2026-11-12T07:00:00Z".into()),
                    ..Default::default()
                },
                delegation_role: Some(attn_protocol::SessionDelegationRole {
                    name: "Pathfinder".into(),
                    icon: Some("map".into()),
                    ..Default::default()
                }),
                dispatcher_session_id: Some(attn_protocol::SessionID::new("s0")),
                ..Default::default()
            };
            for (session, label) in sessions[1..3]
                .iter_mut()
                .zip(["attn--notebook-sync-push", "attn--notebook-sync-folders"])
            {
                session.dispatcher_session_id = Some(attn_protocol::SessionID::new("s-planner"));
                session.closed_dispatchers = Some(vec![planner.clone()]);
                session.label = label.into();
            }
        },
        |_| {},
    );
    world.gesture(|app| app.click(Target::key("tile.a.role")));
    snap(&mut world, "session-chain-closed", dark);
}

fn session_chain_lone(dark: bool) {
    let mut world = popover_world(
        dark,
        |state| {
            let session = first_session(state);
            session.delegation_role = Some(attn_protocol::SessionDelegationRole {
                name: "Builder".into(),
                icon: Some("code".into()),
                ..Default::default()
            });
        },
        |_| {},
    );
    world.gesture(|app| app.click(Target::key("tile.a.role")));
    snap(&mut world, "session-chain-lone", dark);
}

fn session_chain_wide(dark: bool) {
    let mut world = popover_world(
        dark,
        |state| {
            let role = |name: &str, builtin: Option<&str>| attn_protocol::SessionDelegationRole {
                name: name.into(),
                builtin: builtin.map(attn_protocol::BuiltinDelegationRole::from_wire),
                ..Default::default()
            };
            let sessions = state.sessions.as_mut().expect("the tour's sessions");
            for (i, label, dispatcher, agent_state, role) in [
                (
                    0,
                    "attn--native-rewrite",
                    None,
                    "working",
                    Some(role("Orchestrator", Some("orchestrator"))),
                ),
                (
                    1,
                    "attn--native-rewrite-sidebar",
                    Some("s0"),
                    "working",
                    Some(role("Builder", Some("builder"))),
                ),
                (
                    2,
                    "attn--native-rewrite-sidebar-dock",
                    Some("s1"),
                    "pending_approval",
                    Some(role("Reviewer", Some("reviewer"))),
                ),
                (
                    3,
                    "attn--native-rewrite-sidebar-dock-keys",
                    Some("s2"),
                    "idle",
                    None,
                ),
                (
                    4,
                    "attn--native-rewrite-tiles",
                    Some("s0"),
                    "waiting_input",
                    Some(role("Builder", Some("builder"))),
                ),
                (
                    5,
                    "build-and-release-platform-本番の権限を移行する作業ツリー-osaka-secondary",
                    Some("s4"),
                    "working",
                    Some(role("Data-migration verifier for the Tokyo region", None)),
                ),
                (
                    6,
                    "attn--native-rewrite-tiles-codex",
                    Some("s4"),
                    "unknown",
                    None,
                ),
                (
                    7,
                    "attn--native-rewrite-settings",
                    Some("s0"),
                    "scheduled",
                    Some(role("Prototyper", Some("prototyper"))),
                ),
            ] {
                let session = &mut sessions[i];
                session.label = label.into();
                session.dispatcher_session_id = dispatcher.map(attn_protocol::SessionID::new);
                session.state = attn_protocol::SessionState::from_wire(agent_state);
                session.delegation_role = role;
            }
            sessions[1].host = Some("osaka-build-02".into());
            sessions[6].agent = "codex".into();
            let tiles = &mut sessions[4];
            tiles.turn_owed = Some(true);
            tiles.activity = Some(
                "Comparing each tile header piece with the width it measured at 150% text".into(),
            );
            tiles.seed_id = Some("s-tiles".into());
            tiles.pull_requests = Some(vec![SessionPullRequest {
                repository: "github.com/victorarias/attn".into(),
                number: 851,
                url: "https://github.com/victorarias/attn/pull/851".into(),
                title: Some("Tiles: the header measures what it draws".into()),
                created_at: "2026-11-12T07:00:00Z".into(),
                state: "open".into(),
                ci_status: Some("failure".into()),
                status_fetched_at: Some("2026-11-12T08:30:00Z".into()),
                ..SessionPullRequest::default()
            }]);
            let tiles_seed = Seed {
                step_slug: "tiles-measure-their-header".into(),
                ..seed("s-tiles", "Tiles measure their header", "growing", None)
            };
            let notices = Seed {
                step_slug: "notices-land-in-the-inbox".into(),
                wait: Some(attn_protocol::SeedWaitView {
                    note: "Merge once CI is green".into(),
                    deadline: "2026-11-12T13:30:00Z".into(),
                    wakes: attn_protocol::SeedWaitWakes::ClosedSession,
                    resume_blocked: Some("the harness is not installed here".into()),
                    set_at: "2026-11-12T07:30:00Z".into(),
                    tender: Some(attn_protocol::WaitTender {
                        session_id: attn_protocol::SessionID::new("s-gone"),
                        label: "attn--native-rewrite-settings-notices".into(),
                        agent: "claude".into(),
                        dispatcher_session_id: Some(attn_protocol::SessionID::new("s7")),
                        ..Default::default()
                    }),
                    ..Default::default()
                }),
                ..seed("s-notices", "Notices land in the inbox", "growing", None)
            };
            let seeds = state.seeds.get_or_insert_with(Vec::new);
            seeds.extend([tiles_seed, notices]);
            state.seeds_total = Some(seeds.len() as i64);
            state.asks = Some(vec![cache_ask("s4")]);
        },
        |_| {},
    );
    click(&mut world, Target::key("sidebar.session.s4.chain"));
    snap(&mut world, "session-chain-wide", dark);
}

fn session_pr_wide(dark: bool) {
    let pr = |repository: &str, number: i64, state: &str, created: &str, title: Option<&str>| {
        SessionPullRequest {
            repository: repository.into(),
            number,
            url: format!("https://{repository}/pull/{number}"),
            title: title.map(Into::into),
            created_at: created.into(),
            state: state.into(),
            status_fetched_at: Some("2026-11-12T08:30:00Z".into()),
            ..SessionPullRequest::default()
        }
    };
    let (api, web, infra) = (
        "github.com/acme/api",
        "github.com/acme/web",
        "ghe.acme.dev/platform/infra",
    );
    let mut world = popover_world(
        dark,
        |state| {
            first_session(state).pull_requests = Some(vec![
                SessionPullRequest {
                    ci_status: Some("success".into()),
                    review_status: Some("pending".into()),
                    mergeable_state: Some("clean".into()),
                    watching: Some(true),
                    watch_mode: Some(attn_protocol::PullRequestWatchMode::Codex),
                    readiness_state: Some("waiting".into()),
                    readiness_reason: Some("codex_settling".into()),
                    settling_until: Some("2026-11-12T09:03:00Z".into()),
                    watch_health: Some("delayed".into()),
                    watch_error: Some("GitHub rate limit reached; resets at 14:20".into()),
                    watch_last_checked_at: Some("2026-11-12T08:51:00Z".into()),
                    ..pr(
                        api,
                        4521,
                        "open",
                        "2026-11-12T08:40:00Z",
                        Some("Rate-limit the export endpoint per token"),
                    )
                },
                SessionPullRequest {
                    ci_status: Some("failure".into()),
                    review_status: Some("changes_requested".into()),
                    mergeable_state: Some("dirty".into()),
                    watching: Some(true),
                    watch_mode: Some(attn_protocol::PullRequestWatchMode::FormalReview),
                    watch_reviewer: Some("octo-reviewer".into()),
                    readiness_state: Some("blocked".into()),
                    readiness_reason: Some("merge_conflict".into()),
                    ..pr(
                        web,
                        1207,
                        "open",
                        "2026-11-12T08:20:00Z",
                        Some("Export button shows the job's progress"),
                    )
                },
                SessionPullRequest {
                    ci_status: Some("pending".into()),
                    ..pr(
                        api,
                        4519,
                        "open",
                        "2026-11-12T08:00:00Z",
                        Some(
                            "Permissions: migrate the production deploy role in Tokyo, Osaka and Singapore to scoped grants (本番環境のデプロイ権限をスコープ付きの付与に移行する) and remove the legacy role",
                        ),
                    )
                },
                pr(infra, 88, "draft", "2026-11-12T07:40:00Z", None),
                SessionPullRequest {
                    ci_status: Some("success".into()),
                    review_status: Some("approved".into()),
                    mergeable_state: Some("clean".into()),
                    ..pr(
                        infra,
                        87,
                        "open",
                        "2026-11-12T07:20:00Z",
                        Some("Alert on export queue depth"),
                    )
                },
                pr(
                    web,
                    1206,
                    "open",
                    "2026-11-12T07:00:00Z",
                    Some("Fix: export modal loses focus on close"),
                ),
                pr(
                    api,
                    4502,
                    "merged",
                    "2026-11-11T12:00:00Z",
                    Some("Export: stream rows instead of buffering"),
                ),
                pr(
                    web,
                    1199,
                    "merged",
                    "2026-11-11T10:00:00Z",
                    Some("Export history page"),
                ),
                pr(
                    api,
                    4490,
                    "closed",
                    "2026-11-10T10:00:00Z",
                    Some("Spike: export as Parquet"),
                ),
            ]);
        },
        |_| {},
    );
    world.gesture(|app| app.click(Target::key("tile.a.details")));
    snap(&mut world, "session-pr-wide", dark);
}

fn session_usage(dark: bool) {
    let mut world = popover_world(
        dark,
        |state| first_session(state).usage = Some(usage()),
        |_| {},
    );
    click(&mut world, Target::key("tile.a.usage"));
    snap(&mut world, "session-usage", dark);
}

fn session_seed_context(dark: bool) {
    let tended = Seed {
        status: "growing".into(),
        claimed: true,
        tender: Some(PartyView {
            name: "Builder".into(),
            r#ref: attn_protocol::PartyRef::new("session:s0"),
            session_id: Some(attn_protocol::SessionID::new("s0")),
        }),
        ..seed("s-one", "Colors in one place", "growing", None)
    };
    let known = tended.clone();
    let mut world = popover_world(
        dark,
        |state| {
            state.seeds_total = Some(1);
            state.seeds = Some(vec![tended]);
        },
        move |daemon| {
            daemon.on("seed_document_get", move |r: &Request| {
                message(SeedDocumentGetResultMessage {
                    request_id: request_id(r),
                    success: true,
                    document: Some(SeedDocument {
                        seed: known.clone(),
                        notes_total: 1,
                        notes: vec![SeedNote {
                            id: "n-1".into(),
                            kind: "note".into(),
                            body: "Every view now reads its colors from **one module** in attn-ui."
                                .into(),
                            created_at: "2026-11-12T08:30:00Z".into(),
                            author: ActorView {
                                name: "Builder".into(),
                                r#ref: attn_protocol::ActorRef::new("session:s0"),
                            },
                            ..SeedNote::default()
                        }],
                        ..SeedDocument::default()
                    }),
                    ..SeedDocumentGetResultMessage::new()
                })
            });
        },
    );
    press(&mut world, Action::UiCommandPalette);
    world.gesture(|app| app.type_text("Show working agent"));
    world.gesture(|app| app.press("enter"));
    snap(&mut world, "session-seed-context", dark);
}

fn terminal_seed_card(dark: bool) {
    let known = Seed {
        body: "Every view reads its colors from **one module** in attn-ui, so a theme \
               changes them all at once."
            .into(),
        tender: Some(PartyView {
            name: "Builder".into(),
            r#ref: attn_protocol::PartyRef::new("session:s1"),
            session_id: Some(attn_protocol::SessionID::new("s1")),
        }),
        claimed: true,
        ..seed("s-7k3f9m", "Colors in one place", "growing", None)
    };
    let mut world = popover_world(
        dark,
        |state| {
            state.seeds_total = Some(1);
            state.seeds = Some(vec![known]);
        },
        |_| {},
    );
    write(&mut world, "$ attn seed show s-7k3f9m\r\n");
    let at = cell(&world, 20, 0);
    world.gesture(|app| app.runtime.pointer_move(at.0, at.1));
    world.advance(std::time::Duration::from_millis(400));
    snap(&mut world, "terminal-seed-card", dark);
}

const LIVE_AGENT: &str = "3f9a2c4e-8b1d-4c6e-9a7f-2d5e8c1b4a6f";
const CLOSED_AGENT: &str = "c5e81f07-4a36-4f8f-b2d9-7701aa5c9e3d";

fn naming_agents(dark: bool) -> World {
    let mapped = Seed {
        last_execution_id: Some(attn_protocol::SessionID::new(CLOSED_AGENT)),
        ..seed("s-7k3f9m", "Map where uploads retry", "harvested", None)
    };
    let mut world = popover_world(
        dark,
        |state| {
            let sessions = state.sessions.as_mut().expect("the tour's sessions");
            sessions[1].id = attn_protocol::SessionID::new(LIVE_AGENT);
            sessions[1].delegation_role = Some(attn_protocol::SessionDelegationRole {
                name: "Builder".into(),
                builtin: Some(attn_protocol::BuiltinDelegationRole::Builder),
                ..Default::default()
            });
            state.seeds_total = Some(1);
            state.seeds = Some(vec![mapped]);
        },
        |daemon| {
            daemon.on("resolve_sessions", |r: &Request| {
                message(ResolveSessionsResultMessage {
                    request_id: request_id(r),
                    success: true,
                    found: vec![ResolvedSession {
                        r#ref: attn_protocol::session_id::short(CLOSED_AGENT).into_owned(),
                        closed: SessionLedgerEntry {
                            id: attn_protocol::SessionID::new(CLOSED_AGENT),
                            label: "Map where uploads retry".into(),
                            agent: "claude".into(),
                            branch: Some("upload-retry-map".into()),
                            profile_id: ProfileID::new(PROFILE),
                            last_seen: "2026-11-12T06:00:00Z".into(),
                            closed_at: Some("2026-11-12T06:00:00Z".into()),
                            ..SessionLedgerEntry::default()
                        },
                    }],
                    ..ResolveSessionsResultMessage::new()
                })
            });
        },
    );
    let live = attn_protocol::session_id::short(LIVE_AGENT);
    let closed = attn_protocol::session_id::short(CLOSED_AGENT);
    write(
        &mut world,
        &format!("{live} builds the fix\r\n{closed} mapped it; its id is {CLOSED_AGENT}\r\n"),
    );
    world
}

fn terminal_agent_card(dark: bool) {
    let mut world = naming_agents(dark);
    let at = cell(&world, 4, 0);
    world.gesture(|app| app.runtime.pointer_move(at.0, at.1));
    world.advance(std::time::Duration::from_millis(400));
    snap(&mut world, "terminal-agent-card", dark);
}

fn terminal_role_icons(dark: bool) {
    const REVIEWER: &str = "24a1ae04-5d2c-4f7e-8b19-aa01bb02cc03";
    const GARDENER: &str = "ded1de86-3c4a-4b5e-9f60-718293a4b5c6";
    let role = |name: &str, builtin: Option<&str>| attn_protocol::SessionDelegationRole {
        name: name.into(),
        builtin: builtin.map(attn_protocol::BuiltinDelegationRole::from_wire),
        ..Default::default()
    };
    let mut world = popover_world(
        dark,
        |state| {
            let sessions = state.sessions.as_mut().expect("the tour's sessions");
            sessions[1].id = attn_protocol::SessionID::new(LIVE_AGENT);
            sessions[1].delegation_role = Some(role("Builder", Some("builder")));
            sessions[2].id = attn_protocol::SessionID::new(REVIEWER);
            sessions[2].delegation_role = Some(role("Reviewer", Some("reviewer")));
            sessions[3].id = attn_protocol::SessionID::new(GARDENER);
            sessions[3].delegation_role = Some(role("Gardener", None));
            sessions[4].id = attn_protocol::SessionID::new(CLOSED_AGENT);
            state.seeds_total = Some(1);
            state.seeds = Some(vec![seed("s-7k3f9m", "Retry uploads", "growing", None)]);
        },
        |_| {},
    );
    let [builder, reviewer, gardener, plain] =
        [LIVE_AGENT, REVIEWER, GARDENER, CLOSED_AGENT].map(attn_protocol::session_id::short);
    write(
        &mut world,
        &format!(
            "Dispatched {builder} on s-7k3f9m; {reviewer} reviews it.\r\n\
             {gardener} tends it once {builder} lands.\r\n\
             {plain} has no role.\r\n\
             Old forms still work: {} and {REVIEWER}.\r\n\
             A commit 1d4e6f90 stays plain.\r\n",
            &LIVE_AGENT[..8]
        ),
    );
    snap(&mut world, "terminal-role-icons", dark);
}

fn terminal_labels(dark: bool) {
    const CHIEF: &str = "52617e5f-1f0a-4c11-8a51-3f2b6d1c9a01";
    const BUILDER: &str = "ded1de86-0c44-4b0a-9a3e-70f1a2b3c4d5";
    const REVIEWER: &str = "24a1ae04-5d2c-4f7e-8b19-aa01bb02cc03";
    let mut world = popover_world(
        dark,
        |state| {
            let sessions = state.sessions.as_mut().expect("the tour's sessions");
            sessions[0].label = "Agents' ids people can see, find and jump to".into();
            let named = [
                (CHIEF, "Chief", ("Chief", "spark")),
                (BUILDER, "Fix the retry uploader", ("Builder", "code")),
                (REVIEWER, "Review the upload fix", ("Reviewer", "list")),
            ];
            for (session, (id, label, (role, icon))) in sessions[1..].iter_mut().zip(named) {
                session.id = attn_protocol::SessionID::new(id);
                session.label = label.into();
                session.dispatcher_session_id = None;
                session.delegation_role = Some(attn_protocol::SessionDelegationRole {
                    name: role.into(),
                    icon: Some(icon.into()),
                    ..Default::default()
                });
            }
            state.seeds_total = Some(1);
            state.seeds = Some(vec![seed(
                "s-7k3f9m",
                "Colors in one place",
                "growing",
                None,
            )]);
        },
        |daemon| {
            daemon.on("resolve_sessions", |r: &Request| {
                message(ResolveSessionsResultMessage {
                    request_id: request_id(r),
                    success: true,
                    found: vec![ResolvedSession {
                        r#ref: attn_protocol::session_id::short(CLOSED_AGENT).into_owned(),
                        closed: SessionLedgerEntry {
                            id: attn_protocol::SessionID::new(CLOSED_AGENT),
                            label: "Map where uploads retry".into(),
                            agent: "claude".into(),
                            branch: Some("upload-retry-map".into()),
                            profile_id: ProfileID::new(PROFILE),
                            last_seen: "2026-11-12T06:00:00Z".into(),
                            closed_at: Some("2026-11-12T06:00:00Z".into()),
                            ..SessionLedgerEntry::default()
                        },
                    }],
                    ..ResolveSessionsResultMessage::new()
                })
            });
        },
    );
    let [chief, builder, reviewer, closed] =
        [CHIEF, BUILDER, REVIEWER, CLOSED_AGENT].map(attn_protocol::session_id::short);
    write(
        &mut world,
        &format!(
            "Dispatched {builder} on s-7k3f9m; {reviewer} reviews it.\r\n\
             {chief} asked for a summary once {builder} lands.\r\n\
             The map came from {closed}, closed this morning.\r\n\
             Old forms still work: {} and {REVIEWER}\r\n\
             A commit 1d4e6f90 stays plain.\r\n\r\n\
             $ attn agent list\r\n\
             {builder}  builder   wants approval  Fix the retry uploader\r\n\
             {reviewer}  reviewer  scheduled       Review the upload fix\r\n\
             {chief}  chief     waiting         Chief\r\n\
             {closed}  builder   closed          Map where uploads retry\r\n",
            &BUILDER[..8]
        ),
    );
    let mac = attn_testkit::mac();
    world.gesture(|app| {
        app.hold(rune::Mods {
            cmd: true,
            logo: mac,
            ctrl: !mac,
            shift: !mac,
            ..rune::Mods::default()
        })
    });
    press(&mut world, Action::TerminalLabelIds);
    snap(&mut world, "terminal-labels-lantern", dark);
    let theme = if dark { "dark" } else { "light" };
    world.daemon.emit(attn_protocol::SettingsUpdatedMessage {
        settings: Some(
            [("id_labels", "name"), ("theme", theme)]
                .map(|(key, value)| (key.to_owned(), value.into()))
                .into(),
        ),
        ..attn_protocol::SettingsUpdatedMessage::new()
    });
    world.settle();
    snap(&mut world, "terminal-labels-name", dark);
}

fn terminal_closed_card(dark: bool) {
    let mut world = naming_agents(dark);
    world.daemon.on("session_reopen", |r: &Request| {
        message(SessionReopenResultMessage {
            request_id: request_id(r),
            error: Some("the worktree is gone".into()),
            reopen: Some(SessionReopen {
                reason: Some("the worktree ~/projects/api--upload-retry-map is gone".into()),
                actions: vec![attn_protocol::SessionReopenAction::RecreateWorktreeAndReopen],
                ..SessionReopen::default()
            }),
            ..SessionReopenResultMessage::new()
        })
    });
    let at = cell(&world, 4, 1);
    world.gesture(|app| app.runtime.pointer_move(at.0, at.1));
    world.advance(std::time::Duration::from_millis(400));
    snap(&mut world, "terminal-closed-card", dark);
    world.gesture(|app| app.press("mod+i"));
    world.gesture(|app| app.press("r"));
    snap(&mut world, "terminal-closed-card-refused", dark);
}

fn notifications_listed(dark: bool) {
    let notification = |id: &str, severity: &str, title: &str| attn_protocol::Notification {
        id: id.into(),
        kind: "task_failed".into(),
        severity: attn_protocol::NotificationSeverity::from_wire(severity),
        title: title.into(),
        body: "The nightly dependency upgrade stopped before it opened its pull request.".into(),
        created_at: "2030-06-01T07:00:00Z".into(),
        ..attn_protocol::Notification::default()
    };
    let failed = attn_protocol::Notification {
        trigger: "Scheduled run of Nightly dependency upgrade".into(),
        impact: "No pull request was opened for the services repository tonight.".into(),
        cause: "Codex does not trust /home/someone/projects/InternationalEngineeringObservability"
            .into(),
        diagnostic: "stderr: error: this folder is not trusted; run codex trust to allow it".into(),
        actions: Some(vec![attn_protocol::NotificationAction {
            kind: "retry_task".into(),
            label: "Retry".into(),
            target_id: "task-1".into(),
            ..Default::default()
        }]),
        ..notification("failed", "critical", "Nightly dependency upgrade failed")
    };
    let feed = vec![
        failed,
        notification("warn", "warning", "Disk is 92% full on studio"),
        attn_protocol::Notification {
            kind: "supervisor_closed".into(),
            body: "It closed because its seed sync-exo-vault-between-mac-oma was harvested. Nothing is lost: Resume brings it back.".into(),
            actions: Some(vec![attn_protocol::NotificationAction {
                kind: "resume_session".into(),
                label: "Resume".into(),
                target_id: "s-closed".into(),
                ..Default::default()
            }]),
            ..notification("closed", "info", "attn closed exo vault sync")
        },
        attn_protocol::Notification {
            read_at: "2030-06-01T07:05:00Z".into(),
            ..notification("info", "info", "Codex 0.42 is ready to install")
        },
    ];
    let mut world = popover_world(
        dark,
        |_| {},
        move |daemon| {
            let feed = feed.clone();
            daemon.on("notification_list", move |r: &Request| {
                message(NotificationListResultMessage {
                    request_id: request_id(r),
                    success: true,
                    notifications: Some(feed.clone()),
                    ..NotificationListResultMessage::new()
                })
            });
        },
    );
    click(&mut world, Target::key("titlebar.notifications"));
    snap(&mut world, "notifications-listed", dark);
    click(&mut world, Target::key("notifications.row.failed.head"));
    snap(&mut world, "notifications-open", dark);
}

fn notifications_failed(dark: bool) {
    let mut world = popover_world(
        dark,
        |_| {},
        |daemon| {
            daemon.on("notification_list", |r: &Request| {
                message(NotificationListResultMessage {
                    request_id: request_id(r),
                    success: false,
                    error: Some("notification_list failed: database is locked".into()),
                    ..NotificationListResultMessage::new()
                })
            });
        },
    );
    click(&mut world, Target::key("titlebar.notifications"));
    snap(&mut world, "notifications-failed", dark);
}

fn notifications_empty(dark: bool) {
    let mut world = popover_world(
        dark,
        |_| {},
        |daemon| {
            daemon.on("notification_list", |r: &Request| {
                message(NotificationListResultMessage {
                    request_id: request_id(r),
                    success: true,
                    notifications: Some(Vec::new()),
                    ..NotificationListResultMessage::new()
                })
            });
        },
    );
    click(&mut world, Target::key("titlebar.notifications"));
    snap(&mut world, "notifications-empty", dark);
}

fn shared_codex_restart(dark: bool) {
    let mut world = popover_world(
        dark,
        |state| {
            state.shared_codex = Some(SharedCodexState {
                running_version: Some("0.162.1".into()),
                installed_version: Some("0.163.0".into()),
                latest_version: Some("0.163.0".into()),
                restart: attn_protocol::SharedCodexRestart::Pending,
                blockers: Some(
                    [("s0", "turn"), ("s2", "approval")]
                        .iter()
                        .map(|(session, reason)| SharedCodexBlocker {
                            session_id: attn_protocol::SessionID::new(*session),
                            reason: attn_protocol::SharedCodexBlockerReason::from_wire(*reason),
                        })
                        .collect(),
                ),
                ..SharedCodexState::default()
            })
        },
        |_| {},
    );
    click(&mut world, Target::role("button").name("Restart now"));
    snap(&mut world, "shared-codex-restart", dark);
}

fn floating_states(dark: bool) {
    let mut world = with_document(dark);
    press(&mut world, Action::FileOpen);
    world.gesture(|app| app.type_text("nothing matches this"));
    snap(&mut world, "opener-no-match", dark);

    let mut world = with_document(dark);
    press(&mut world, Action::ProfileSwitch);
    world.gesture(|app| app.type_text("n"));
    snap(&mut world, "profile-switcher-new", dark);

    let mut world = with_document(dark);
    press(&mut world, Action::ProfileSwitch);
    tap(&mut world, Key::Backspace);
    snap(&mut world, "profile-switcher-delete", dark);

    let mut world = quick_capture_world(dark);
    world.capture_gesture(|panel| panel.click(Target::key("capture.recent")));
    snap_capture(&mut world, "quick-capture-recent", dark);
}

/// The smallest window at the largest text, where a dialog keeps 501 points.
const SMALLEST_TEXT: &str = "1.5";

fn dialogs_smallest(dark: bool) {
    let long =
        "pending_approval agent in worktree attn--ds-dialogs-palette-with-a-long-branch-name";
    let mut world = popover_world(
        dark,
        |state| {
            if let Some(settings) = state.settings.as_mut() {
                settings.insert("uiScale".into(), SMALLEST_TEXT.into());
            }
            first_session(state).label = long.into();
            state.shared_codex = Some(SharedCodexState {
                running_version: Some("0.162.1".into()),
                installed_version: Some("0.163.0-alpha.7+linux.landing-runner".into()),
                latest_version: Some("0.163.0".into()),
                restart: attn_protocol::SharedCodexRestart::Pending,
                blockers: Some(
                    [("s0", "turn"), ("s2", "approval")]
                        .iter()
                        .map(|(session, reason)| SharedCodexBlocker {
                            session_id: attn_protocol::SessionID::new(*session),
                            reason: attn_protocol::SharedCodexBlockerReason::from_wire(*reason),
                        })
                        .collect(),
                ),
                ..SharedCodexState::default()
            })
        },
        |_| {},
    );
    world.resize((800.0, 600.0));
    click(&mut world, Target::role("button").name("Restart now"));
    snap(&mut world, "shared-codex-restart-smallest", dark);

    let mut world = popover_world(
        dark,
        |state| {
            if let Some(settings) = state.settings.as_mut() {
                settings.insert("uiScale".into(), SMALLEST_TEXT.into());
            }
            first_session(state).label = long.into();
        },
        |_| {},
    );
    world.resize((800.0, 600.0));
    press(&mut world, Action::UiCommandPalette);
    world.gesture(|app| app.type_text("context window"));
    tap(&mut world, Key::Enter);
    world.gesture(|app| app.type_text("eight hundred thousand"));
    tap(&mut world, Key::Enter);
    snap(&mut world, "context-cap-smallest-refused", dark);
}

const HOME_BUILD: &str = "0.14.0 (source git:home, protocol current)";
const OLD_BUILD: &str = "0.13.0 (source git:old, protocol old)";

fn outpost(id: &str, build: &str, phase: Option<&str>, outcome: Option<&str>) -> OutpostInfo {
    OutpostInfo {
        id: id.into(),
        name: id.into(),
        destination: format!("{id}:7777"),
        state: attn_protocol::OutpostState::Connected,
        reach: attn_protocol::OutpostReach::Reachable,
        state_since: "2026-11-12T08:00:00Z".into(),
        build: Some(build.into()),
        update: phase.map(|phase| OutpostUpdate {
            phase: attn_protocol::OutpostUpdatePhase::from_wire(phase),
            outcome: outcome.map(Into::into),
            cause: None,
        }),
        ..OutpostInfo::default()
    }
}

fn outposts_banner(dark: bool, name: &str, outposts: Vec<OutpostInfo>) {
    let mut world = popover_world(
        dark,
        |state| {
            state.home_build = Some(HOME_BUILD.into());
            state.outposts = Some(outposts);
        },
        |_| {},
    );
    snap(&mut world, name, dark);
}

fn outposts_banners(dark: bool) {
    outposts_banner(
        dark,
        "banner-outposts-differ",
        vec![outpost("studio", OLD_BUILD, None, None)],
    );
    outposts_banner(
        dark,
        "banner-outposts-updating",
        vec![
            outpost("studio", OLD_BUILD, Some("building"), None),
            outpost("ai-sandbox", OLD_BUILD, Some("sending"), None),
        ],
    );
    outposts_banner(
        dark,
        "banner-outposts-failed",
        vec![outpost(
            "studio",
            OLD_BUILD,
            Some("failed"),
            Some("ssh: connect to host studio port 22: Connection timed out"),
        )],
    );
    outposts_banner(
        dark,
        "banner-outposts-done",
        vec![outpost("studio", HOME_BUILD, Some("done"), None)],
    );
}

fn update_outpost(id: &str, state: &str, detail: Option<&str>) -> UpdateOutpostProgress {
    UpdateOutpostProgress {
        id: id.into(),
        name: id.into(),
        state: attn_protocol::UpdateOutpostState::from_wire(state),
        detail: detail.map(Into::into),
        ..UpdateOutpostProgress::default()
    }
}

fn update_banner(
    dark: bool,
    name: &str,
    phase: &str,
    outcome: Option<&str>,
    outposts: Vec<UpdateOutpostProgress>,
) {
    let run = UpdateRun {
        id: "u1".into(),
        install_kind: "release_app".into(),
        log_path: "/tmp/u1.log".into(),
        phase: attn_protocol::UpdatePhase::from_wire(phase),
        outcome: outcome.map(Into::into),
        outposts,
        ..UpdateRun::default()
    };
    let mut world = popover_world(dark, |state| state.update_run = Some(run), |_| {});
    snap(&mut world, name, dark);
}

fn update_banners(dark: bool) {
    update_banner(
        dark,
        "banner-update-running",
        "outposts",
        None,
        vec![
            update_outpost("studio", "staging", Some("building")),
            update_outpost("ai-sandbox", "switching", None),
        ],
    );
    update_banner(
        dark,
        "banner-update-failed",
        "failed",
        Some("The update failed: studio could not switch to the new build."),
        vec![
            update_outpost("studio", "failed", Some("ssh: Connection timed out")),
            update_outpost("ai-sandbox", "done", None),
        ],
    );
    update_banner(
        dark,
        "banner-update-done",
        "done",
        Some("attn is up to date."),
        vec![update_outpost("studio", "done", None)],
    );
    update_banner(
        dark,
        "banner-update-skipped",
        "done",
        Some("attn is up to date. studio was skipped: it was offline."),
        vec![update_outpost("studio", "skipped", None)],
    );
}

fn an_outpost_behind(
    dark: bool,
    name: &str,
    phase: &str,
    outcome: Option<&str>,
    row: UpdateOutpostProgress,
) {
    let behind = OutpostInfo {
        state: attn_protocol::OutpostState::Connecting,
        ..outpost("ai-sandbox", HOME_BUILD, None, None)
    };
    let run = UpdateRun {
        id: "u1".into(),
        install_kind: "source_app".into(),
        target_build: HOME_BUILD.into(),
        log_path: "/tmp/u1.log".into(),
        phase: attn_protocol::UpdatePhase::from_wire(phase),
        outcome: outcome.map(Into::into),
        outposts: vec![row, update_outpost("studio", "done", None)],
        ..UpdateRun::default()
    };
    let mut world = popover_world(
        dark,
        |state| {
            state.home_build = Some(HOME_BUILD.into());
            state.outposts = Some(vec![behind]);
            state.update_run = Some(run);
        },
        |_| {},
    );
    snap(&mut world, name, dark);
}

fn outposts_behind(dark: bool) {
    an_outpost_behind(
        dark,
        "banner-update-outpost-slow",
        "outposts",
        None,
        update_outpost("ai-sandbox", "switching", None),
    );
    an_outpost_behind(
        dark,
        "banner-update-outpost-not-back",
        "done",
        Some(
            "attn is now running 0.14.0. ai-sandbox switched to it, but did not connect again within 2 minutes.",
        ),
        UpdateOutpostProgress {
            build: Some(HOME_BUILD.into()),
            reason: Some(attn_protocol::UpdateFailureReason::NotBack),
            action: Some("Update outpost".into()),
            ..update_outpost(
                "ai-sandbox",
                "failed",
                Some("did not connect again within 2 minutes"),
            )
        },
    );
    an_outpost_behind(
        dark,
        "banner-update-outpost-came-back",
        "done",
        Some("attn is now running 0.14.0."),
        update_outpost("ai-sandbox", "done", None),
    );
}

fn at_the_smallest_window(state: &mut InitialStateMessage) {
    state
        .settings
        .get_or_insert_default()
        .insert("uiScale".into(), "1.5".into());
}

const NO_SPACE: &str = "cat: write error: No space left on device";

fn could_not_stage(hosts: &[&str]) -> UpdateRun {
    let each: Vec<String> = hosts.iter().map(|h| format!("{h}: {NO_SPACE}")).collect();
    UpdateRun {
        id: "u1".into(),
        install_kind: "release_app".into(),
        log_path: "/tmp/u1.log".into(),
        phase: attn_protocol::UpdatePhase::Failed,
        outcome: Some(format!(
            "could not stage {}. attn did not restart. Log: /Users/sam/.attn/update/run-20261119.log",
            each.join("; ")
        )),
        outposts: hosts
            .iter()
            .map(|h| UpdateOutpostProgress {
                id: (*h).into(),
                name: (*h).into(),
                state: attn_protocol::UpdateOutpostState::Failed,
                detail: Some(NO_SPACE.into()),
                ..UpdateOutpostProgress::default()
            })
            .collect(),
        ..UpdateRun::default()
    }
}

fn press_if_shown(world: &mut World, key: &str) {
    if world.screen().find(Target::key(key)).is_some() {
        click(world, Target::key(key));
    }
}

fn smallest_update_banner(dark: bool, name: &str, hosts: &[&str], open: bool) {
    let run = could_not_stage(hosts);
    let mut world = popover_world(
        dark,
        |state| {
            at_the_smallest_window(state);
            state.update_run = Some(run);
        },
        |_| {},
    );
    world.resize((800.0, 600.0));
    if open {
        press_if_shown(&mut world, "update-run.details");
    }
    snap(&mut world, name, dark);
}

fn smallest_open_run(dark: bool, name: &str, phase: &str, outposts: Vec<UpdateOutpostProgress>) {
    let run = UpdateRun {
        id: "u1".into(),
        install_kind: "release_app".into(),
        log_path: "/tmp/u1.log".into(),
        phase: attn_protocol::UpdatePhase::from_wire(phase),
        outposts,
        ..UpdateRun::default()
    };
    let mut world = start(popover_daemon(dark, at_the_smallest_window, |_| {}));
    world.resize((800.0, 600.0));
    world.daemon.emit(UpdateChangedMessage {
        run,
        ..UpdateChangedMessage::new()
    });
    world.settle();
    snap(&mut world, name, dark);
}

fn distinct_errors(count: usize) -> Vec<UpdateOutpostProgress> {
    (1..=count)
        .map(|n| UpdateOutpostProgress {
            id: format!("o{n}"),
            name: format!("ci-runner-{n:02}.build-and-validation.platform.example.org"),
            state: attn_protocol::UpdateOutpostState::Failed,
            detail: Some(format!(
                "ssh: connect to host ci-runner-{n:02}.example.org port 22: Connection timed out"
            )),
            ..UpdateOutpostProgress::default()
        })
        .collect()
}

fn smallest_codex_wait(dark: bool, name: &str, count: usize, open: bool) {
    let mut world = start(popover_daemon(
        dark,
        |state| {
            at_the_smallest_window(state);
            let sessions = state.sessions.get_or_insert_default();
            let template = sessions[0].clone();
            sessions.clear();
            let mut blockers = Vec::new();
            for n in 1..=count {
                let id = attn_protocol::SessionID::new(format!("waiting-{n}"));
                sessions.push(Session {
                    id: id.clone(),
                    label: format!(
                        "attn--fix-native-terminal-focus-when-reopening-an-old-codex-session-{n}"
                    ),
                    ..template.clone()
                });
                blockers.push(SharedCodexBlocker {
                    session_id: id,
                    reason: attn_protocol::SharedCodexBlockerReason::Starting,
                });
            }
            state.shared_codex = Some(SharedCodexState {
                blockers: Some(blockers),
                ..codex("pending")
            });
        },
        |_| {},
    ));
    world.resize((800.0, 600.0));
    if open {
        press_if_shown(&mut world, "codex-updates.details");
    }
    snap(&mut world, name, dark);
}

fn smallest_banners(dark: bool) {
    for count in [1, 12, 18, 100] {
        smallest_open_run(
            dark,
            &format!("banner-update-errors-{count}-smallest"),
            "outposts",
            distinct_errors(count),
        );
    }
    smallest_open_run(
        dark,
        "banner-update-staging-smallest",
        "staging",
        [
            "connecting",
            "building",
            "downloading",
            "sending",
            "verifying",
        ]
        .iter()
        .enumerate()
        .map(|(i, step)| UpdateOutpostProgress {
            id: format!("o{i}"),
            name: format!("ci-runner-{i:02}.build-and-validation.platform.example.org"),
            state: attn_protocol::UpdateOutpostState::Staging,
            detail: Some((*step).into()),
            ..UpdateOutpostProgress::default()
        })
        .collect(),
    );
    smallest_codex_wait(dark, "banner-codex-1-smallest", 1, false);
    smallest_codex_wait(dark, "banner-codex-12-smallest", 12, false);
    smallest_codex_wait(dark, "banner-codex-12-open-smallest", 12, true);
    let many = [
        "build-linux-primary.us-east-1.example.dev",
        "ci-runner-07.build-and-validation.platform.example.org",
        "studio",
    ];
    smallest_update_banner(dark, "banner-update-failed-smallest", &many[..1], false);
    smallest_update_banner(dark, "banner-update-many-failed-smallest", &many, false);
    smallest_update_banner(dark, "banner-update-many-failed-open-smallest", &many, true);
    let twelve: Vec<String> = (1..=12)
        .map(|n| format!("ci-runner-{n:02}.build-and-validation.platform.example.org"))
        .collect();
    let twelve: Vec<&str> = twelve.iter().map(String::as_str).collect();
    smallest_update_banner(dark, "banner-update-twelve-failed-smallest", &twelve, false);
    smallest_update_banner(
        dark,
        "banner-update-twelve-failed-open-smallest",
        &twelve,
        true,
    );
    let mut world = popover_world(
        dark,
        |state| {
            at_the_smallest_window(state);
            let mut blockers = Vec::new();
            for (n, session) in state.sessions.iter_mut().flatten().enumerate() {
                session.label = format!(
                    "attn--fix-native-terminal-focus-when-reopening-an-old-codex-session-{}",
                    n + 1
                );
                blockers.push(SharedCodexBlocker {
                    session_id: session.id.clone(),
                    reason: attn_protocol::SharedCodexBlockerReason::Starting,
                });
            }
            state.shared_codex = Some(SharedCodexState {
                blockers: Some(blockers),
                ..codex("pending")
            });
        },
        |_| {},
    );
    world.resize((800.0, 600.0));
    snap(&mut world, "banner-codex-many-smallest", dark);
    press_if_shown(&mut world, "codex-updates.details");
    for _ in 0..40 {
        let focused = world.screen().focused().and_then(|n| n.key);
        if focused.is_some_and(|k| k.ends_with(".go") && k.contains("-4.")) {
            break;
        }
        world.gesture(|app| app.press("tab"));
    }
    snap(&mut world, "banner-codex-many-open-smallest", dark);
    let names = [
        "attn--fix-native-terminal-focus-when-reopening-an-old-codex-session-in-another-desktop",
        "共有エージェントの更新で保留中の承認要求を再起動後も保持するための回帰テスト追加",
    ];
    let mut world = popover_world(
        dark,
        |state| {
            at_the_smallest_window(state);
            for (session, name) in state.sessions.iter_mut().flatten().zip(names) {
                session.label = name.into();
            }
            let ids: Vec<attn_protocol::SessionID> = state
                .sessions
                .iter()
                .flatten()
                .take(2)
                .map(|s| s.id.clone())
                .collect();
            state.shared_codex = Some(SharedCodexState {
                blockers: Some(
                    ids.iter()
                        .zip(["starting", "turn"])
                        .map(|(id, reason)| SharedCodexBlocker {
                            session_id: id.clone(),
                            reason: attn_protocol::SharedCodexBlockerReason::from_wire(reason),
                        })
                        .collect(),
                ),
                ..codex("pending")
            });
        },
        |_| {},
    );
    world.resize((800.0, 600.0));
    snap(&mut world, "banner-codex-waiting-smallest", dark);
    for (name, open) in [
        ("banner-daemon-warnings-smallest", false),
        ("banner-daemon-warnings-open-smallest", true),
    ] {
        let mut world = popover_world(
            dark,
            |state| {
                at_the_smallest_window(state);
                state.warnings = Some(
                    START_WARNINGS
                        .iter()
                        .map(|message| attn_protocol::DaemonWarning {
                            code: "worker_recovery_partial".into(),
                            message: (*message).into(),
                        })
                        .collect(),
                );
            },
            |_| {},
        );
        world.resize((800.0, 600.0));
        if open {
            press_if_shown(&mut world, "daemon-warnings.details");
        }
        snap(&mut world, name, dark);
    }
}

/// Every start warning the daemon can send at once, worded as it words them.
const START_WARNINGS: [&str; 6] = [
    "PTY recovery skipped 3 workers due to transient unavailability.",
    "Deferred marking 4 tracked sessions idle because PTY recovery was incomplete.",
    "2 sessions can be recovered from a previous daemon run.",
    "Removed 5 non-recoverable sessions from a previous daemon run.",
    "6 tracked sessions were expected to be running but no worker was recovered; they were marked idle.",
    "Recovered workers were missing metadata for 1 sessions.",
];

fn codex(restart: &str) -> SharedCodexState {
    SharedCodexState {
        running_version: Some("0.162.1".into()),
        installed_version: Some("0.163.0".into()),
        latest_version: Some("0.163.0".into()),
        restart: attn_protocol::SharedCodexRestart::from_wire(restart),
        ..SharedCodexState::default()
    }
}

fn codex_banner(
    dark: bool,
    name: &str,
    codex: SharedCodexState,
    serve: impl FnOnce(&Daemon),
    then: impl FnOnce(&mut World),
) {
    let mut world = popover_world(dark, |state| state.shared_codex = Some(codex), serve);
    then(&mut world);
    snap(&mut world, name, dark);
}

fn codex_banners(dark: bool) {
    let available = SharedCodexState {
        installed_version: Some("0.162.1".into()),
        latest_version: Some("0.164.0".into()),
        ..codex("none")
    };
    let install = |world: &mut World| {
        click(world, Target::key("codex-updates.install"));
    };
    codex_banner(
        dark,
        "banner-codex-available",
        available.clone(),
        |_| {},
        |_| {},
    );
    codex_banner(
        dark,
        "banner-codex-installing",
        available.clone(),
        |daemon| {
            daemon.on("install_codex_update", |_| ());
        },
        install,
    );
    codex_banner(
        dark,
        "banner-codex-install-failed",
        available,
        |daemon| {
            daemon.on("install_codex_update", |r: &Request| {
                message(InstallCodexUpdateResultMessage {
                    request_id: Some(request_id(r)),
                    success: false,
                    error: Some("codex update exited 1".into()),
                    ..InstallCodexUpdateResultMessage::new()
                })
            });
        },
        install,
    );
    let blockers = [("s0", "turn"), ("s2", "approval"), ("s1", "starting")]
        .iter()
        .map(|(session, reason)| SharedCodexBlocker {
            session_id: attn_protocol::SessionID::new(*session),
            reason: attn_protocol::SharedCodexBlockerReason::from_wire(*reason),
        })
        .collect::<Vec<_>>();
    codex_banner(
        dark,
        "banner-codex-waiting",
        SharedCodexState {
            blockers: Some(blockers.clone()),
            ..codex("pending")
        },
        |_| {},
        |_| {},
    );
    codex_banner(
        dark,
        "banner-codex-draining",
        SharedCodexState {
            blockers: Some(blockers[..2].to_vec()),
            force_at: Some("2026-11-12T09:01:05Z".into()),
            ..codex("restarting")
        },
        |_| {},
        |_| {},
    );
    codex_banner(
        dark,
        "banner-codex-restarting",
        codex("restarting"),
        |_| {},
        |_| {},
    );
    codex_banner(
        dark,
        "banner-codex-failed",
        SharedCodexState {
            error: Some("approval_policy = \"untrusted\" is no longer supported".into()),
            ..codex("failed")
        },
        |_| {},
        |_| {},
    );
    codex_banner(
        dark,
        "banner-codex-old-tiles",
        SharedCodexState {
            running_version: Some("0.163.0".into()),
            stale_sessions: Some(vec![
                attn_protocol::SessionID::new("s0"),
                attn_protocol::SessionID::new("s2"),
            ]),
            ..codex("none")
        },
        |_| {},
        |_| {},
    );
}

fn overview(dark: bool) {
    let tile = |kind: &str, id: &str, params: &str| json!({"type": "tile", "tile_id": id, "tile_kind": kind, "tile_params": params});
    let mut state = initial(dark, document_tile("m", "/repo/plan.md"), seeds());
    {
        let desktops = state.desktops.as_mut().expect("the tour's desktops");
        let mut panes = vec![agent_pane(DESKTOP, "a", "s0")];
        panes.extend((1..4).map(|n| agent_pane(DESKTOP, &format!("p{n}"), &format!("s{n}"))));
        let stack = below(pane("p1"), tile("seed", "g", "s-one"));
        desktops[0] = desktop(
            DESKTOP,
            "2",
            row(vec![
                pane("a"),
                document_tile("m", "/repo/plan.md"),
                stack,
                tile("browser", "w", "https://docs.example.com/attn"),
                pane("p2"),
                pane("p3"),
            ]),
            panes,
        );
        desktops.truncate(1);
        let others = (4..STATES.len())
            .map(|n| agent_pane("d-above", &format!("p{n}"), &format!("s{n}")))
            .collect::<Vec<_>>();
        let row_above = row((4..STATES.len()).map(|n| pane(&format!("p{n}"))));
        desktops.push(Desktop {
            shortcut_slot: Some(1),
            ..desktop("d-above", "1", row_above, others)
        });
        desktops.push(Desktop {
            tree_json: String::new(),
            shortcut_slot: Some(3),
            ..desktop("d-empty", "3", Value::Null, vec![])
        });
    }
    let daemon = scripted().state(state);
    daemon.on("seed_document_get", |r: &Request| {
        message(SeedDocumentGetResultMessage {
            request_id: request_id(r),
            success: true,
            document: seeds()
                .into_iter()
                .find(|s| s.id == r["seed_id"])
                .map(|seed| SeedDocument {
                    seed,
                    ..SeedDocument::default()
                }),
            ..SeedDocumentGetResultMessage::new()
        })
    });
    let mut world = start(daemon);
    deliver(&mut world, "/repo/plan.md", DOCUMENT, None);
    write(&mut world, BOXES);
    press(&mut world, Action::DesktopOverview);
    snap(&mut world, "overview", dark);
    tap(&mut world, Key::Down);
    snap(&mut world, "overview-empty", dark);
}

fn shoot(out: PathBuf, scheme: Option<String>, only: Vec<String>) -> bool {
    if let Some(id) = &scheme {
        let ids: Vec<&str> = attn_ui::colors::SCHEMES.iter().map(|s| s.id).collect();
        assert!(
            ids.contains(&id.as_str()),
            "{id} is not a color scheme; schemes: {ids:?}"
        );
    }
    OUT.set(out);
    SCHEME.set(scheme);
    ONLY.set(only.into_iter().map(|pattern| (pattern, false)).collect());
    let report = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |panic| {
        SCENE.with_borrow(|scene| {
            if !scene.is_empty() {
                eprintln!("screenshot_tour: drawing {scene} failed");
            }
        });
        report(panic);
    }));
    for dark in [true, false] {
        scene("sidebar_and_terminal", || sidebar_and_terminal(dark));
        scene("sidebar_crew_and_empty", || sidebar_crew_and_empty(dark));
        scene("sidebar_crew_icons", || sidebar_crew_icons(dark));
        scene("sidebar_bot_marks", || sidebar_bot_marks(dark, false));
        scene("sidebar_bot_marks", || sidebar_bot_marks(dark, true));
        scene("bots_outside_their_list", || {
            bots_outside_their_list(dark, false)
        });
        scene("bots_outside_their_list", || {
            bots_outside_their_list(dark, true)
        });
        scene("bot_question_card", || bot_question_card(dark));
        scene("bot_question_card_with_two_questions", || {
            bot_question_card_with_two_questions(dark)
        });
        scene("bot_question_header", || bot_question_header(dark));
        scene("bot_reply_to_come", || bot_reply_to_come(dark));
        scene("bot_workers", || bot_workers(dark));
        scene("bot_exchange", || bot_exchange(dark));
        scene("bot_routine_runs", || bot_routine_runs(dark));
        scene("bot_details", || bot_details(dark));
        scene("bot_skills", || bot_skills(dark));
        scene("bot_memory", || bot_memory(dark));
        scene("sidebar_automations", || sidebar_automations(dark));
        scene("tile_headers", || tile_headers(dark, false));
        scene("agent_sublines", || agent_sublines(dark));
        scene("browser_tile", || browser_tile(dark));
        for (name, machines, alone) in [
            ("machines-typical", machines_typical(), None),
            ("machines-unreachable", machines_unreachable(), None),
            ("machines-single", machines_typical()[2..].to_vec(), None),
            ("machines-wide", machines_typical(), Some(window().0)),
            ("machines-narrow", machines_typical(), Some(800.0)),
        ] {
            scene("machines_tile", || {
                machines_tile(dark, name, machines, alone)
            });
        }
        scene("machines_tile", || machines_started(dark));
        scene("machines_tile", || machines_agent(dark));
        scene("machines_tile", || machines_machine(dark));
        scene("machines_tile", || machines_earlier(dark));
        scene("machines_tile", || machines_processes(dark));
        scene("machines_limits", || machines_limits(dark));
        scene("machines_limit_of_an_agent", || {
            machines_limit_of_an_agent(dark)
        });
        scene("machines_tile", || machines_routing(dark));
        scene("settings_machines_health", || {
            settings_machines_health(dark)
        });
        for (name, machines, card) in [
            (
                "machines-button-all-ok",
                vec![("home", "ok"), ("oma", "ok"), ("ai-sandbox", "ok")],
                false,
            ),
            ("machines-button-one", vec![("home", "busy")], false),
            (
                "machines-button-two",
                vec![("home", "ok"), ("oma", "strained")],
                false,
            ),
            (
                "machines-button-three",
                vec![("home", "ok"), ("oma", "ok"), ("ai-sandbox", "unreachable")],
                false,
            ),
            ("machines-button-six", SIX_MACHINES.to_vec(), false),
            ("machines-button-card", SIX_MACHINES.to_vec(), true),
        ] {
            scene("machines_button", || {
                machines_button(dark, name, machines_of(&machines), card)
            });
        }
        scene("tile_headers", || tile_headers(dark, true));
        scene("supervisor_chip", || supervisor_chip(dark, false));
        scene("supervisor_chip", || supervisor_chip(dark, true));
        scene("tile_focus", || tile_focus(dark));
        scene("shelf", || shelf(dark, false));
        scene("shelf", || shelf(dark, true));
        scene("shelf_peek", || shelf_peek(dark));
        scene("shelf_width_label", || shelf_width_label(dark));
        scene("shelf_stack", || shelf_stack(dark));
        scene("review_stop", || review_stop(dark));
        scene("garden", || garden(dark));
        scene("garden_dock", || garden_dock(dark));
        scene("garden_dock_plot", || garden_dock_plot(dark));
        scene("garden_seed", || garden_seed(dark));
        scene("garden_dock_seed", || garden_dock_seed(dark));
        scene("garden_empty", || garden_empty(dark));
        scene("garden_dock_empty", || garden_dock_empty(dark));
        scene("garden_board", || garden_board(dark));
        scene("garden_dock_search", || garden_dock_search(dark));
        scene("garden_dock_search_full", || garden_dock_search_full(dark));
        scene("garden_search_body", || garden_search_body(dark, false));
        scene("garden_search_body", || garden_search_body(dark, true));
        scene("garden_board_menu", || garden_board_menu(dark));
        scene("garden_board_plot", || garden_board_plot(dark));
        scene("garden_beds_list", || garden_beds_list(dark));
        scene("garden_beds_board", || garden_beds_board(dark));
        scene("garden_beds_dock", || garden_beds_dock(dark));
        scene("garden_seed_resume_unreachable", || {
            garden_seed_resume_unreachable(dark)
        });
        scene("garden_seed_tile", || garden_seed_tile(dark));
        scene("settings_page", || settings_page(dark));
        scene("settings_agents", || settings_agents(dark));
        scene("settings_chat", || settings_chat(dark));
        scene("settings_agents_missing_hovered", || {
            settings_agents_missing_hovered(dark)
        });
        scene("shortcut_editor", || shortcut_editor(dark));
        scene("close_desktop", || close_desktop(dark));
        scene("module_approves_pull_request", || {
            module_approves_pull_request(dark)
        });
        scene("palette", || palette(dark));
        scene("palette_no_match", || palette_no_match(dark));
        scene("module_rows", || module_rows(dark));
        scene("opener", || opener(dark));
        scene("opener_outposts", || opener_outposts(dark, false));
        scene("opener_outpost_scope", || opener_outposts(dark, true));
        scene("context_cap", || context_cap(dark));
        scene("asks_before", || asks_before(dark));
        scene("asks_with_parts", || asks_with_parts(dark));
        scene("module_prompts", || module_prompts(dark));
        scene("sender_pairing", || sender_pairing(dark));
        scene("terminal_overlays", || terminal_overlays(dark));
        scene("terminal_filter", || terminal_filter(dark));
        scene("tile_notices", || tile_notices(dark));
        scene("daemon_reconnecting", || daemon_reconnecting(dark));
        scene("daemon_start_failed", || daemon_start_failed(dark));
        scene("daemon_unresponsive", || {
            daemon_unresponsive(dark);
        });
        scene("daemon_unresponsive_details", || {
            daemon_unresponsive_details(dark)
        });
        scene("daemon_refused", || daemon_refused(dark));
        scene("home_unreachable", || home_unreachable(dark));
        scene("home_refused_build", || home_refused_build(dark));
        scene("remote_home_desktop", || remote_home_desktop(dark));
        scene("remote_home_launcher", || remote_home_launcher(dark));
        scene("remote_home_folder_chooser", || {
            remote_home_folder_chooser(dark)
        });
        scene("notice_failed", || notice_failed(dark));
        scene("leader", || leader(dark));
        scene("callout", || callout(dark));
        scene("tile_window", || tile_window(dark));
        scene("launch_tiles", || launch_tiles(dark));
        scene("launcher_dialog", || launcher_dialog(dark));
        scene("launcher_lists", || launcher_lists(dark));
        scene("launcher_dialog_last", || launcher_dialog_last(dark));
        scene("launcher_where", || launcher_where(dark));
        scene("launcher_empty_desktop", || launcher_empty_desktop(dark));
        scene("launcher_browse", || launcher_browse(dark));
        scene("automation_hour", || automation_hour(dark));
        scene("automation_time_zones", || automation_time_zones(dark));
        scene("launcher_yolo_caption", || launcher_yolo_caption(dark));
        scene("launcher_missing_harness", || {
            launcher_missing_harness(dark)
        });
        scene("launcher_outposts", || launcher_outposts(dark, false, None));
        scene("launcher_outposts_inline", || {
            launcher_outposts(dark, true, None)
        });
        scene("launcher_outposts_browse", || {
            launcher_outposts(dark, false, Some("~/projects/"))
        });
        scene("launcher_routed", || launcher_routed(dark, Routed::Rows));
        scene("launcher_routed_typed", || {
            launcher_routed(dark, Routed::Typed)
        });
        scene("launcher_routed_places", || {
            launcher_routed(dark, Routed::Places)
        });
        scene("launcher_routed_clone", || {
            launcher_routed(dark, Routed::Cold)
        });
        scene("launcher_routed_tips", || {
            launcher_routed(dark, Routed::Tips)
        });
        scene("launcher_routed_tips_alone", || {
            launcher_routed_tips_alone(dark)
        });
        scene("launcher_routed_unread", || {
            launcher_routed(dark, Routed::Unread)
        });
        scene("launcher_routed_unread_path", || {
            launcher_routed(dark, Routed::UnreadPath)
        });
        scene("shortcuts", || shortcuts(dark));
        scene("agent_palette", || agent_palette(dark));
        scene("profile_switcher", || profile_switcher(dark));
        scene("whats_new", || whats_new(dark, 0, "whats-new"));
        scene("whats_new", || whats_new(dark, 1, "whats-new-more-colors"));
        scene("settings_brout", || settings_brout(dark));
        scene("settings_analytics", || settings_analytics(dark));
        scene("settings_costs", || settings_costs(dark));
        scene("settings_skills", || settings_skills(dark));
        scene("settings_analytics_populated", || {
            settings_analytics_populated(dark, false)
        });
        scene("settings_analytics_cjk", || settings_analytics_cjk(dark));
        scene("settings_analytics_show_all", || {
            settings_analytics_show_all(dark)
        });
        scene("settings_analytics_smallest", || {
            settings_analytics_populated(dark, true)
        });
        scene("ledger", || ledger(dark));
        scene("asks", || asks(dark));
        scene("asks_diagram", || asks_diagram(dark));
        scene("asks_commands", || asks_commands(dark));
        scene("asks_alerts_and_folds", || asks_alerts_and_folds(dark));
        scene("asks_reopened", || asks_reopened(dark));
        scene("asks_empty", || asks_empty(dark));
        scene("asks_choices", || asks_choices(dark));
        scene("asks_sections", || asks_sections(dark, false));
        scene("asks_sections_stacked", || asks_sections(dark, true));
        scene("asks_grouped", || asks_grouped(dark, false));
        scene("asks_grouped_stacked", || asks_grouped(dark, true));
        scene("asks_waiting_one", || {
            asks_waiting(dark, 1, "asks-waiting-one")
        });
        scene("asks_waiting_many", || {
            asks_waiting(dark, 12, "asks-waiting-many")
        });
        scene("asks_preview", || asks_preview(dark));
        scene("asks_labels", || asks_labels(dark));
        scene("asks_panel_tabs", || asks_panel_tabs(dark, false));
        scene("asks_panel_tabs", || asks_panel_tabs(dark, true));
        scene("asks_panel_column", || asks_panel_column(dark));
        scene("video_player", || video_player(dark));
        scene("notebook", || notebook(dark));
        scene("notebook_tree", || notebook_tree(dark));
        scene("review_keys", || review_keys(dark));
        scene("review_file", || review_file(dark));
        scene("review_focused", || review_focused(dark));
        scene("review_walkthrough", || review_walkthrough(dark));
        scene("review_beside", || review_beside(dark));
        scene("review_popped_narrow", || review_popped_narrow(dark));
        scene("review_server_missing", || review_server_missing(dark));
        scene("review_search", || review_search(dark));
        scene("review_send_sheet", || review_send_sheet(dark));
        scene("review_search_found", || review_search_found(dark));
        scene("review_search_nothing", || review_search_nothing(dark));
        scene("review_search_failed", || review_search_failed(dark));
        scene("review_nav_uses", || review_nav_uses(dark));
        scene("review_nav_type", || review_nav_type(dark));
        scene("review_nav_picking", || review_nav_picking(dark));
        scene("review_nav_failed", || review_nav_failed(dark));
        scene("review_nav_offer", || review_nav_offer(dark));
        scene("review_edit", || review_edit(dark));
        scene("review_edit_refused", || review_edit_refused(dark));
        scene("review_diagram", || review_diagram(dark));
        scene("review_send_beside", || review_send_beside(dark));
        scene("review_composer", || review_composer(dark));
        scene("review_composer_beside", || review_composer_beside(dark));
        scene("ledger_seeded", || ledger_seeded(dark));
        scene("ledger_worktrees", || ledger_worktrees(dark));
        scene("ledger_smallest", || ledger_smallest(dark));
        scene("ledger_failed", || ledger_failed(dark));
        scene("chief_setup", || chief_setup(dark));
        scene("home", || home(dark));
        scene("home_empty", || home_empty(dark));
        scene("home_whats_new", || home_whats_new(dark));
        scene("home_desktop", || home_desktop(dark));
        scene("desktop_islands", || desktop_islands(dark));
        scene("tiles_of_a_lost_machine", || tiles_of_a_lost_machine(dark));
        scene("palette_chief", || palette_chief(dark));
        scene("manage_crew", || {
            manage_crew(dark, "chief", "launch", "crew-launch")
        });
        scene("manage_crew", || {
            manage_crew(dark, "scout", "charter", "crew-charter")
        });
        scene("manage_crew", || {
            manage_crew(dark, "scout", "handoffs", "crew-handoffs")
        });
        scene("manage_crew", || {
            manage_crew(dark, "scout", "seeds", "crew-seeds")
        });
        scene("notifications", || notifications(dark));
        scene("cleanup_warnings", || cleanup_warnings(dark));
        scene("session_menu", || session_menu(dark));
        scene("queue_home", || queue_home(dark));
        scene("queue_agent_list", || queue_agent_list(dark));
        scene("queue_seeded_home", || queue_seeded_home(dark));
        scene("queue_runs", || queue_runs(dark, false, "queue-runs"));
        scene("queue_runs", || queue_runs(dark, true, "queue-tree-open"));
        scene("queue_seeded_agent", || queue_seeded_agent(dark));
        scene("queue_bar", || queue_bar(dark));
        scene("queue_bar_runs_peek", || queue_bar_runs_peek(dark));
        scene("queue_bar_crowded", || queue_bar_crowded(dark));
        scene("queue_bar_peek", || queue_bar_peek(dark));
        scene("queue_v2", || queue_v2(dark, false));
        scene("queue_v2_module", || queue_v2(dark, true));
        scene("queue_family", || queue_family(dark));
        scene("queue_tree", || queue_tree(dark));
        scene("queue_family_module", || queue_family_module(dark));
        scene("queue_family_picker", || queue_family_picker(dark));
        scene("queue_family_desktops", || queue_family_desktops(dark));
        scene("queue_v2_tile", || queue_v2_tile(dark, false));
        scene("queue_v2_tile", || queue_v2_tile(dark, true));
        scene("title_bar_critical_bar", || title_bar_critical(dark, true));
        scene("title_bar_critical_sidebar", || {
            title_bar_critical(dark, false)
        });
        scene("rail", || rail(dark));
        scene("chrome_smallest", || chrome_smallest(dark));
        scene("session_seeds", || session_seeds(dark));
        scene("markdown_selection", || markdown_selection(dark));
        scene("annotation_selection", || annotation_selection(dark));
        scene("annotation_comment", || annotation_comment(dark));
        scene("annotation_saved_shot", || annotation_saved_shot(dark));
        scene("annotation_notes", || annotation_notes(dark));
        scene("annotation_send_menu", || annotation_send_menu(dark));
        scene("markdown_reader", || markdown_reader(dark));
        scene("markdown_missing", || markdown_missing(dark));
        scene("chat_tile", || chat_tile(dark));
        scene("chat_limits", || chat_limits(dark));
        scene("chat_tile_working", || chat_tile_working(dark));
        scene("chat_live_calls", || chat_live_calls(dark));
        scene("chat_live_thoughts", || chat_live_thoughts(dark));
        scene("chat_background", || chat_background(dark));
        scene("chat_program", || chat_program(dark));
        scene("chat_compaction_claude", || chat_compaction_claude(dark));
        scene("chat_compacting_codex", || chat_compacting_codex(dark));
        scene("chat_compaction_agy", || chat_compaction_agy(dark));
        scene("chat_approval_one", || chat_approval_one(dark));
        scene("chat_approval_two", || chat_approval_two(dark));
        scene("chat_approval_refused", || chat_approval_refused(dark));
        scene("chat_approval_typing", || chat_approval_typing(dark));
        scene("chat_approval_lasting", || chat_approval_lasting(dark));
        scene("chat_approval_pattern", || chat_approval_pattern(dark));
        scene("chat_approval_in_force", || chat_approval_in_force(dark));
        scene("settings_approvals", || settings_approvals(dark));
        scene("chat_tile_signed_out", || chat_tile_signed_out(dark));
        scene("chat_tree", || chat_tree(dark));
        scene("chat_setup", || chat_setup(dark));
        scene("chat_tile_opening", || chat_tile_opening(dark));
        scene("chat_model_picker", || chat_model_picker(dark));
        scene("chat_attnx", || chat_attnx(dark));
        scene("chat_attnx_full", || chat_attnx_full(dark));
        scene("settings_chat_attnx", || settings_chat_attnx(dark));
        scene("snooze_menu", || snooze_menu(dark));
        scene("rename_session", || rename_session(dark));
        scene("session_chain_row", || session_chain_row(dark));
        scene("session_chain_hover", || session_chain_hover(dark));
        scene("session_chain_tile", || session_chain_tile(dark));
        scene("session_chain_closed", || session_chain_closed(dark));
        scene("session_chain_lone", || session_chain_lone(dark));
        scene("session_pr_details", || session_pr_details(dark));
        scene("session_chain_wide", || session_chain_wide(dark));
        scene("session_pr_wide", || session_pr_wide(dark));
        scene("session_usage", || session_usage(dark));
        scene("session_seed_context", || session_seed_context(dark));
        scene("terminal_seed_card", || terminal_seed_card(dark));
        scene("terminal_agent_card", || terminal_agent_card(dark));
        scene("terminal_role_icons", || terminal_role_icons(dark));
        scene("terminal_closed_card", || terminal_closed_card(dark));
        scene("terminal_labels", || terminal_labels(dark));
        scene("notifications_empty", || notifications_empty(dark));
        scene("notifications_listed", || notifications_listed(dark));
        scene("notifications_failed", || notifications_failed(dark));
        scene("overview", || overview(dark));
        scene("settings_delegation", || settings_delegation(dark));
        scene("settings_delegation_table", || {
            settings_delegation_table(dark)
        });
        scene("settings_bottom", || {
            settings_bottom(dark, "general", "appearance")
        });
        scene("settings_section", || {
            settings_section(dark, "machines", "machines", &[], |_| {})
        });
        scene("settings_machines_move", || settings_machines_move(dark));
        scene("settings_machines_remove_dial_in", || {
            settings_machines_remove_dial_in(dark)
        });
        scene("settings_section", || {
            settings_section(dark, "experimental", "experimental", &[], |_| {})
        });
        scene("settings_phones", || settings_phones(dark));
        scene("settings_phones_rules", || settings_phones_rules(dark));
        scene("settings_section", || {
            settings_section(dark, "plugins", "plugins", &[], failing_plugin)
        });
        scene("settings_updates", || settings_updates(dark));
        scene("settings_nightly", || settings_nightly(dark));
        scene("settings_event_bus", || settings_event_bus(dark));
        scene("settings_desktop", || {
            let mut world = settings_world(
                dark,
                "desktop",
                "files",
                &[
                    ("projects_directory", "~/projects"),
                    ("notebook.root.effective", "/Users/me/attn-notebook"),
                    ("worktree_cleanup_idle_days", "7"),
                ],
                |_| {},
                |_| {},
            );
            snap(&mut world, "settings-desktop", dark);
        });
        scene("settings_browser", || settings_browser(dark));
        scene("settings_smallest", || settings_smallest(dark));
        scene("settings_sounds", || settings_sounds(dark));
        scene("settings_section", || {
            settings_section(
                dark,
                "hygiene",
                "attention queue",
                &[
                    ("auto_settle_arm_seconds", "30"),
                    ("auto_settle_countdown_seconds", "15"),
                ],
                |_| {},
            )
        });
        scene("settings_background", || {
            settings_section(dark, "backgroundAgents", "background agents", &[], |_| {})
        });
        scene("settings_background_compaction", || {
            let mut world = settings_world(
                dark,
                "backgroundAgents",
                "background agents",
                &[
                    ("activity.config", r#"{"agent":"claude"}"#),
                    ("activity.enabled", "true"),
                ],
                |_| {},
                |_| {},
            );
            snap(&mut world, "settings-backgroundAgents-compaction", dark);
        });
        scene("settings_section", || {
            settings_section(dark, "backgroundTasks", "task runner", &[], populated_tasks)
        });
        scene("settings_connectivity", || settings_connectivity(dark));
        scene("settings_models", || settings_models(dark));
        scene("settings_models_chats", || settings_models_chats(dark));
        scene("settings_bottom", || {
            settings_bottom(dark, "agents", "agents")
        });
        scene("settings_bottom", || {
            settings_bottom(dark, "experimental", "experimental")
        });
        scene("settings_page_states", || settings_page_states(dark));
        scene("settings_missing_states", || settings_missing_states(dark));
        scene("settings_pricing", || settings_pricing(dark));
        scene("settings_route_picker", || settings_route_picker(dark));
        scene("settings_route_picker_kinds", || {
            settings_route_picker_kinds(dark)
        });
        scene("route_picker_callers", || route_picker_callers(dark));
        scene("background_provider_picker", || {
            background_provider_picker(dark)
        });
        scene("settings_refused_rows", || settings_refused_rows(dark));
        scene("settings_smallest_pages", || settings_smallest_pages(dark));
        scene("settings_plugin_priority_refused", || {
            settings_plugin_priority_refused(dark)
        });
        scene("automation_new", || automation_new(dark));
        scene("automations_empty", || automations_empty(dark));
        scene("automations_listed", || automations_listed(dark));
        scene("automations_selected", || automations_selected(dark));
        scene("automation_edit", || automation_edit(dark));
        scene("automation_github", || automation_github(dark));
        scene("automation_advanced", || automation_advanced(dark));
        scene("automations_trouble", || automations_trouble(dark));
        scene("automations_smallest", || automations_smallest(dark));
        scene("automations_failed", || automations_failed(dark));
        scene("automation_load_failed", || automation_load_failed(dark));
        scene("diagnostic_report", || diagnostic_report(dark));
        scene("diagnostic_report_save_failed", || {
            diagnostic_report_save_failed(dark)
        });
        scene("quick_capture_empty", || quick_capture_empty(dark));
        scene("quick_capture", || quick_capture(dark));
        scene("quick_capture_mailboxes", || quick_capture_mailboxes(dark));
        scene("notebook_file", || notebook_file(dark));
        scene("notebook_finder", || notebook_finder(dark));
        scene("notebook_note", || notebook_note(dark));
        scene("notebook_manuscript", || notebook_manuscript(dark));
        scene("notebook_manuscript_narrow", || {
            notebook_manuscript_narrow(dark)
        });
        scene("notebook_tile_empty", || notebook_tile_empty(dark));
        scene("notebook_tile_note", || notebook_tile_note(dark));
        scene("block_document", || block_document(dark));
        scene("notebook_tile_finder", || notebook_tile_finder(dark));
        scene("notebook_tile_find", || notebook_tile_find(dark));
        for (tile, failure) in [
            (false, Failure::Conflict),
            (false, Failure::WriteError),
            (true, Failure::Conflict),
            (true, Failure::WriteError),
            (false, Failure::LongWriteError),
            (true, Failure::LongWriteError),
        ] {
            scene("notebook_failed_save", || {
                notebook_failed_save(dark, tile, failure)
            });
        }
        scene("desktop_naming", || desktop_naming(dark));
        scene("crew_smallest", || crew_smallest(dark));
        scene("shared_codex_restart", || shared_codex_restart(dark));
        scene("outposts_banners", || outposts_banners(dark));
        scene("update_banners", || update_banners(dark));
        scene("outposts_behind", || outposts_behind(dark));
        scene("codex_banners", || codex_banners(dark));
        scene("smallest_banners", || smallest_banners(dark));
        scene("dialogs_smallest", || dialogs_smallest(dark));
        scene("floating_states", || floating_states(dark));
    }
    let unmatched: Vec<String> = ONLY.with_borrow(|only| {
        only.iter()
            .filter(|(_, matched)| !matched)
            .map(|(pattern, _)| pattern.clone())
            .collect()
    });
    for pattern in &unmatched {
        eprintln!("screenshot_tour: --only {pattern} names no screen");
    }
    FAILED.with_borrow(|failed| {
        if !failed.is_empty() {
            let path = OUT.with_borrow(|out| out.join("failed.txt"));
            std::fs::write(&path, failed.join("\n") + "\n")
                .unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            eprintln!(
                "screenshot_tour: {} scenes could not run, listed in {}",
                failed.len(),
                path.display()
            );
        }
    });
    unmatched.is_empty()
}

fn pngs(dir: &std::path::Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .unwrap_or_else(|e| panic!("{}: {e}", dir.display()))
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter(|n| n.ends_with(".png"))
        .collect();
    names.sort();
    names
}

fn marked(base: &RgbImage, after: &RgbImage) -> (usize, RgbImage) {
    let mut differ = 0;
    let rgb = base
        .as_raw()
        .as_chunks::<3>()
        .0
        .iter()
        .zip(after.as_raw().as_chunks::<3>().0)
        .flat_map(|(b, a)| {
            if a == b {
                b.iter().map(|c| 192 + c / 4).collect::<Vec<_>>()
            } else {
                differ += 1;
                vec![255, 0, 0]
            }
        })
        .collect();
    (
        differ,
        RgbImage::from_raw(base.width(), base.height(), rgb).expect("as many pixels as before"),
    )
}

#[expect(
    clippy::print_stdout,
    reason = "screenshot tour reports pixel diffs to stdout"
)]
fn compare(base: PathBuf, after: PathBuf, diff: PathBuf) -> bool {
    let names = pngs(&base);
    assert_eq!(names, pngs(&after), "the two runs shot different screens");
    let workers = std::thread::available_parallelism().map_or(1, usize::from);
    let per_worker = names.len().div_ceil(workers).max(1);
    let results: Vec<Result<usize, String>> = std::thread::scope(|threads| {
        let workers: Vec<_> = names
            .chunks(per_worker)
            .map(|chunk| {
                let (base, after, diff) = (&base, &after, &diff);
                threads.spawn(move || {
                    chunk
                        .iter()
                        .map(|name| compare_screen(name, base, after, diff))
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        workers
            .into_iter()
            .flat_map(|w| w.join().expect("a compare worker"))
            .collect()
    });
    let mut changed = Vec::new();
    for (name, result) in names.iter().zip(results) {
        match result {
            Err(resized) => changed.push(resized),
            Ok(differ) => {
                if differ > 0 {
                    changed.push(format!("{name}: {differ} pixels differ"));
                }
                println!("{name}: {differ} pixels differ");
            }
        }
    }
    for change in &changed {
        eprintln!("{change}");
    }
    let added: Vec<String> = ["clips.tsv", "overlaps.tsv"]
        .iter()
        .flat_map(|list| added_findings(&base, &after, list))
        .collect();
    for finding in &added {
        eprintln!("{finding}");
    }
    changed.is_empty() && added.is_empty()
}

fn added_findings(base: &std::path::Path, after: &std::path::Path, list: &str) -> Vec<String> {
    let findings = |dir: &std::path::Path| -> std::collections::BTreeSet<String> {
        let lines = std::fs::read_to_string(dir.join(list)).unwrap_or_default();
        lines
            .lines()
            .filter_map(|line| match line.split('\t').collect::<Vec<_>>()[..] {
                [screen, "", _hidden, said] if list == "clips.tsv" => {
                    Some(format!("{list}: {screen}: {said}"))
                }
                [screen, "", a, b] => Some(format!("{list}: {screen}: {a} / {b}")),
                _ => None,
            })
            .collect()
    };
    findings(after)
        .difference(&findings(base))
        .map(|finding| format!("{finding} is new"))
        .collect()
}

fn compare_screen(
    name: &str,
    base: &std::path::Path,
    after: &std::path::Path,
    diff: &std::path::Path,
) -> Result<usize, String> {
    let read = |dir: &std::path::Path| {
        image::open(dir.join(name))
            .unwrap_or_else(|e| panic!("{e}"))
            .into_rgb8()
    };
    let (b, a) = (read(base), read(after));
    if b.dimensions() != a.dimensions() {
        return Err(format!(
            "{name}: {}x{} became {}x{}",
            b.width(),
            b.height(),
            a.width(),
            a.height()
        ));
    }
    let (differ, image) = marked(&b, &a);
    if differ > 0 {
        std::fs::create_dir_all(diff).expect("the diff folder");
        image.save(diff.join(name)).expect("a diff image");
    }
    Ok(differ)
}

/// The tour's scenes are locals of one function, whose frame is over 8 MiB, a main thread's whole
/// stack, and under 16.
const STACK: usize = 64 << 20;

fn main() -> std::process::ExitCode {
    // SAFETY: no other thread runs yet. A new schedule takes this machine's zone.
    unsafe { std::env::set_var("TZ", "Europe/Stockholm") };
    std::thread::Builder::new()
        .stack_size(STACK)
        .spawn(asked)
        .expect("the tour's thread starts")
        .join()
        .unwrap_or(std::process::ExitCode::FAILURE)
}

fn asked() -> std::process::ExitCode {
    let args: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    let words: Vec<&str> = args.iter().filter_map(|a| a.to_str()).collect();
    match (words.first().copied(), &args[..]) {
        (Some("shoot"), [_, out, ..]) if words.len() == args.len() => {
            let mut scheme = None;
            let mut only = Vec::new();
            let mut run = TOUR;
            let mut rest = &words[2..];
            while let Some((flag, after)) = rest.split_first() {
                rest = after;
                if *flag == "--long" {
                    run.long = true;
                    continue;
                }
                let Some((value, after)) = rest.split_first() else {
                    return usage_error();
                };
                rest = after;
                match *flag {
                    "--scheme" => scheme = Some((*value).to_owned()),
                    "--only" => only.push((*value).to_owned()),
                    "--scene" => {
                        SCENES.with_borrow_mut(|scenes| scenes.push((*value).to_owned()));
                    }
                    "--window" => match value
                        .split_once('x')
                        .and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?)))
                    {
                        Some(window) => run.window = window,
                        None => return usage_error(),
                    },
                    "--text" => match value.parse() {
                        Ok(text) => run.text = text,
                        Err(_) => return usage_error(),
                    },
                    _ => return usage_error(),
                }
            }
            MODE.set(run);
            if !shoot(out.clone(), scheme, only) {
                return std::process::ExitCode::FAILURE;
            }
        }
        (Some("compare"), [_, base, after, diff]) => {
            if !compare(base.clone(), after.clone(), diff.clone()) {
                return std::process::ExitCode::FAILURE;
            }
        }
        _ => return usage_error(),
    }
    std::process::ExitCode::SUCCESS
}

fn usage_error() -> std::process::ExitCode {
    eprintln!(
        "usage: screenshot_tour shoot OUT [--scheme ID] [--only PATTERN]... [--window WxH] [--text SCALE] [--long] | compare BASE AFTER DIFF"
    );
    std::process::ExitCode::from(2)
}

fn click(world: &mut World, target: Target) {
    let key = world
        .screen()
        .get(target.clone())
        .key
        .unwrap_or_else(|| panic!("{target:?} has no key to click by"));
    let seen = |app: &mut attn_testkit::Driver| {
        app.runtime
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some(key.as_str()) && !e.exiting)
            .unwrap_or_else(|| panic!("{key} is not laid out"))
    };
    let mut middle = (0.0, 0.0);
    world.gesture(|app| {
        let it = seen(app);
        if it.visible != it.rect {
            app.update(|_, tx| tx.scroll_into_view(key.clone()));
        }
    });
    world.gesture(|app| {
        let [x, y, w, h] = seen(app).visible;
        middle = (x + w / 2.0, y + h / 2.0);
        app.move_to(middle);
    });
    world.gesture(|app| {
        let it = seen(app);
        let hit = app.runtime.element_at(middle.0, middle.1);
        assert!(
            it.visible[2] > 0.0
                && it.visible[3] > 0.0
                && hit
                    .as_ref()
                    .is_some_and(|hit| hit.path() == it.path
                        || hit.path().starts_with(&format!("{}/", it.path))),
            "{key} is out of view: a click at its middle lands on {:?}",
            hit.as_ref().map(|hit| hit.path().to_owned())
        );
        app.click_at(middle);
    });
}

fn unfold_tree(world: &mut World, notebook: &str) {
    if world
        .screen()
        .find(Target::key(format!("{notebook}.files")))
        .is_none()
    {
        let fold = format!("{notebook}.fold.tree");
        click(world, Target::key(fold));
    }
}
