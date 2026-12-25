use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use attn_protocol::{ModuleScreenReportMessage, ScreenProblem};
use attn_rt::files;
use attn_rt::receive::{From, Holds, Recovery, Rules, within_profile};
use parking_lot::Mutex;

use crate::daemon::{Daemon, Features};

/// The desktop_ids of a report for a module's screen in the title bar and in its shelf.
const MODULE_TITLE_BAR: &str = "module.title-bar";
const MODULE_SHELF: &str = "module.shelf";

#[derive(Default)]
pub struct ModuleScreenReports(Mutex<HashMap<u64, HashMap<Place, Report>>>);

#[derive(PartialEq, Eq, Hash)]
struct Place {
    desktop: String,
    tile: String,
}

struct Report {
    profile: String,
    screen: ScreenRun,
    problem: String,
    line: i64,
    warnings: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScreenRun {
    pub module: String,
    pub screen: String,
    pub version: i64,
}

/// What the apps said about one screen of the version that runs.
#[derive(Default)]
pub struct ScreenState {
    pub shown: bool,
    pub problems: Vec<ScreenProblem>,
    pub warnings: Vec<String>,
}

impl ModuleScreenReports {
    /// Whether an app shows a screen of the module in a tile or in the sidebar. A screen in the title
    /// bar or its shelf shows whenever its window does, so it does not count.
    pub fn shows_module(&self, profile: &str, module: &str) -> bool {
        let clients = self.0.lock();
        let mut reports = clients.values().flatten();
        reports.any(|(place, report)| {
            place.desktop != MODULE_TITLE_BAR
                && place.desktop != MODULE_SHELF
                && report.profile == profile
                && report.screen.module == module
        })
    }

    fn said(&self, profile: &str, run: &ScreenRun, fix: &str) -> ScreenState {
        let clients = self.0.lock();
        let (mut said, mut warnings) = (ScreenState::default(), BTreeSet::new());
        for report in clients.values().flat_map(HashMap::values) {
            if report.profile != profile || report.screen != *run {
                continue;
            }
            said.shown = true;
            warnings.extend(report.warnings.iter().cloned());
            let is_known = said
                .problems
                .iter()
                .any(|known| known.line == report.line && known.text == report.problem);
            if !report.problem.is_empty() && !is_known {
                said.problems.push(ScreenProblem {
                    line: report.line,
                    text: report.problem.clone(),
                    fix: fix.into(),
                });
            }
        }
        said.warnings = warnings.into_iter().collect();
        said
    }
}

impl Daemon {
    async fn handle_module_screen_report(
        self: Arc<Self>,
        from: From<Daemon>,
        msg: ModuleScreenReportMessage,
    ) {
        let reports = &self.modules.screen_reports.0;
        let place = Place {
            desktop: msg.desktop_id,
            tile: msg.tile_id,
        };
        if !msg.runs {
            if let Some(places) = reports.lock().get_mut(&from.client.id) {
                places.remove(&place);
            }
            return;
        }
        let profile = from.client.selected_profile();
        let (d, of, module) = (self.clone(), profile.clone(), msg.module.clone());
        let runs = files::run(move |fs| {
            let found = d.modules.store.get(fs, &of, &module);
            found.is_ok_and(|module| module.runs())
        });
        if !runs.await {
            return self.logf(&format!(
                "module screen report: no module {} runs in profile {profile}",
                msg.module
            ));
        }
        let report = Report {
            profile: profile.clone(),
            screen: ScreenRun {
                module: msg.module.clone(),
                screen: msg.screen,
                version: msg.version,
            },
            problem: msg.problem.unwrap_or_default(),
            line: msg.line.unwrap_or_default(),
            warnings: msg.warnings.unwrap_or_default(),
        };
        reports
            .lock()
            .entry(from.client.id)
            .or_default()
            .insert(place, report);
        self.module_shows(&profile, &msg.module).await;
    }

    pub fn module_screen_state(&self, profile: &str, run: &ScreenRun) -> ScreenState {
        let fix = format!(
            "Fix the script in a copy from attn module pull {}, then push the copy: each window runs the new version at once, and this problem goes once it runs well.",
            run.module
        );
        self.modules.screen_reports.said(profile, run, &fix)
    }
}

pub fn register(f: &mut Features) {
    f.commands.app(
        Daemon::handle_module_screen_report,
        Holds,
        within_profile(|d: &Daemon, profile, m: &ModuleScreenReportMessage| {
            Box::pin(async move {
                match m.runs {
                    true => d.require_desktop_in_profile(profile, &m.desktop_id).await,
                    false => Ok(()),
                }
            })
        }),
        Recovery::Served,
        Rules {
            unlogged: true,
            ..Rules::default()
        },
    );
    f.client_gone(|d, client| async move {
        d.modules.screen_reports.0.lock().remove(&client.id);
    });
}
