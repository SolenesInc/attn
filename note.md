Rebuild **Settings → Files and locations** onto `SettingGroup` and `SettingItem` (seed `s-r9r70r`, approved in ask `a-cyzwpb`):

- Grouped rows across **Files**, **Notebook**, conditional **File openers** (while `modules_enabled` is on), and **Worktree cleanup**, trimming inline prose and removing page header pills.
- Renamed **Projects Directory** → **Projects folder**, **Run the editor in a terminal** → **Run editor in a terminal**, **Worktree sweep** → **Worktree cleanup**, and **Save unfinished changes before removing** → **Remove worktrees with unfinished changes**.
- Kept input focus stable in `number_control` / `text_control` when the `Saved` mark appears or disappears, and added `switch_row`, `NumberRow::copy`, and `TextRow` in `settings/controls.rs` for this page and upcoming Settings rebuild slices of `s-r9r70r`.
- Moved removed explanations to `docs/guide/reference/{desktops,annotations,sessions}.md`, updated `docs/guide/reference/using-outposts.md` and `drive-attn` feature maps, and refreshed `rust/attn-asks/testdata/values.json` and wire tests.

### Screenshots (`screenshot_tour`, 0 overlaps / 0 clips)

Normal viewport (1440×900, dark):

![Files and locations (dark)](https://land-feed.caketroll.cloud/m/SolenesInc/attn/b106d1b728d124605b1a485259aece7ae35935d854d1969a098fce29f346c201.png)

Normal viewport (1440×900, light):

![Files and locations (light)](https://land-feed.caketroll.cloud/m/SolenesInc/attn/9932ff1d59d385303c4d8d278bd01873faa1b7d6ec691847c3b69975ed355706.png)

Smallest viewport (800×600, `uiScale=1.5`, long CJK path, dark):

![Files and locations narrow (dark)](https://land-feed.caketroll.cloud/m/SolenesInc/attn/18d1bd7bfb1aa4b7cb938f631e2a3a670334edf88c114afbfb1d06cc963205f9.png)

Smallest viewport (800×600, `uiScale=1.5`, long CJK path, light):

![Files and locations narrow (light)](https://land-feed.caketroll.cloud/m/SolenesInc/attn/398bc5691c40bb6e4adc7e33830d6da491f4030041b33147ce7dfb1503ea9d45.png)

### Pre-landing verification and review

- Checks: `make check-types`, `cargo fmt --all --check`, native policy scripts (`native-clippy-allows`, `native-color-policy`, `native-host-reads`, `native-test-key-labels`, `cargo-feature-drift native`), `attn-asks --test texts reading`, `attn-app` clippy (`-D warnings`), and named `settings::desktop::`, `settings::file_openers::`, and `settings` search/refusal/ack wire tests.
- Reviewers: adversarial pre-landing reader (`finding.md`) and `verify-docs` + `verify-tests` reader. Confirmed and fixed P1 contradiction in `docs/guide/reference/desktops.md` (outpost file openers), stale `"Run the editor in a terminal"` labels in `sessions.md` and `using-outposts.md`, `annotations.md` paragraph order and raw tool name, `sessions.md` worktree-save redundancy, and tightened wire tests (`settings.rs`, `settings/desktop.rs`). Zero P0/P1 findings in Rust code.
