use attn_protocol::OnboardingPath;
use attn_rt::golang::filepath;
use attn_transcript::prompts::{cut_at_rune, render_text};

use super::{CHARTER_FILE_NAME, MAX_HANDOFF_BYTES};

pub const HANDOFFS_DIR_NAME: &str = "handoffs";
pub const MAX_HELD_SEEDS: usize = 10;
pub const MAX_HELD_HANDOFF_BYTES: usize = 1200;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HeldSeed {
    pub id: String,
    pub slug: String,
    pub title: String,
    pub handoff: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PlotReady {
    pub id: String,
    pub slug: String,
    pub title: String,
    pub ready: usize,
}

/// What a crew member is told when its day starts.
#[derive(Debug, Clone, Default)]
pub struct Priming {
    pub member: String,
    pub name: String,
    pub home_dir: String,
    pub charter_path: String,
    pub cwd: String,
    pub awareness_dirs: Vec<String>,
    pub chief: bool,
    pub notebook_root: String,
    pub previous_chief: String,
    pub onboarding: OnboardingPath,
    pub agent_tools: bool,

    pub charter: String,
    pub handoff: String,
    pub handoff_name: String,
    pub older_handoffs: Vec<String>,

    pub garden_read: bool,
    pub held: Vec<HeldSeed>,
    pub held_total: usize,
    pub plots: Vec<PlotReady>,
}

pub fn charter_written(charter: &str) -> bool {
    !charter.trim().is_empty()
}

/// The latest first, because a name starts with its time.
pub fn sort_handoff_names(names: &mut [String]) {
    names.sort_unstable_by(|a, b| b.cmp(a));
}

fn flag(on: bool) -> &'static str {
    if on { "true" } else { "false" }
}

impl Priming {
    pub fn block(&self) -> String {
        if self.member.trim().is_empty() {
            return String::new();
        }
        let handoffs_dir = filepath::join(&[&self.home_dir, HANDOFFS_DIR_NAME]);
        let letter = filepath::join(&[&handoffs_dir, &self.handoff_name]);
        let values: [(&str, &str); 18] = [
            ("display_name", &self.name),
            ("home_dir", &self.home_dir),
            ("has_charter", flag(charter_written(&self.charter))),
            (
                "charter_path",
                &filepath::join(&[&self.home_dir, CHARTER_FILE_NAME]),
            ),
            ("cwd", self.cwd.trim()),
            ("awareness_dirs", &list(backticked(&self.awareness_dirs))),
            ("handoff_name", &self.handoff_name),
            ("handoffs_dirname", HANDOFFS_DIR_NAME),
            ("handoffs_dir", &handoffs_dir),
            (
                "older_handoffs",
                &backticked(&self.older_handoffs).join(", "),
            ),
            ("handoff", &inline_handoff(self.handoff.trim(), &letter)),
            ("garden_holdings", &self.garden_section()),
            ("chief", flag(self.chief)),
            ("notebook_root", &self.notebook_root),
            ("previous_chief", &self.previous_chief),
            ("onboarding", flag(!self.onboarding.is_empty())),
            (
                "onboarding_tour",
                flag(self.onboarding == OnboardingPath::Tour),
            ),
            ("agent_tools", flag(self.agent_tools)),
        ];
        render_text("crew", "priming", &values)
    }

    pub fn garden_section(&self) -> String {
        if self.member.trim().is_empty() {
            return String::new();
        }
        let total = match self.held_total > self.held.len() {
            true => self.held_total.to_string(),
            false => String::new(),
        };
        let values: [(&str, &str); 6] = [
            ("garden_read", flag(self.garden_read)),
            ("held_seeds", &self.held_seed_entries()),
            ("held_total", &total),
            ("held_limit", &self.held.len().to_string()),
            ("plot_ready", &self.plot_ready_lines()),
            ("agent_tools", flag(self.agent_tools)),
        ];
        render_text("crew", "garden", &values)
    }

    fn held_seed_entries(&self) -> String {
        let entries = self.held.iter().map(|seed| {
            let note = match seed.handoff.trim() {
                "" => "No handoff note yet.".into(),
                text => format!("Freshest handoff: {}", self.inline_held(text, &seed.id)),
            };
            format!("`{}` {} — {}\n{note}", seed.id, seed.slug, seed.title)
        });
        entries.collect::<Vec<_>>().join("\n\n")
    }

    fn plot_ready_lines(&self) -> String {
        let plots = self.plots.iter();
        let lines =
            plots.map(|plot| format!("- `{}` {} — {} ready", plot.id, plot.slug, plot.ready));
        lines.collect::<Vec<_>>().join("\n")
    }

    fn inline_held(&self, text: &str, seed_id: &str) -> String {
        if text.len() <= MAX_HELD_HANDOFF_BYTES {
            return text.into();
        }
        let values: [(&str, &str); 5] = [
            ("text", cut_at_rune(text, MAX_HELD_HANDOFF_BYTES)),
            ("limit", &MAX_HELD_HANDOFF_BYTES.to_string()),
            ("total", &text.len().to_string()),
            ("seed", seed_id),
            ("agent_tools", flag(self.agent_tools)),
        ];
        render_text("crew", "trimmed-note", &values)
    }
}

fn inline_handoff(text: &str, path: &str) -> String {
    if text.len() <= MAX_HANDOFF_BYTES {
        return text.into();
    }
    let values: [(&str, &str); 4] = [
        ("text", cut_at_rune(text, MAX_HANDOFF_BYTES)),
        ("limit", &MAX_HANDOFF_BYTES.to_string()),
        ("total", &text.len().to_string()),
        ("path", path),
    ];
    render_text("crew", "truncated-handoff", &values)
}

fn backticked(values: &[String]) -> Vec<String> {
    let values = values.iter().map(|value| value.trim());
    values
        .filter(|value| !value.is_empty())
        .map(|value| format!("`{value}`"))
        .collect()
}

fn list(values: Vec<String>) -> String {
    match &values[..] {
        [] => String::new(),
        [only] => only.clone(),
        [before @ .., last] => format!("{} and {last}", before.join(", ")),
    }
}
