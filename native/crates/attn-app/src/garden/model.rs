use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use attn_protocol::{Seed, SeedCheck, SeedCheckTally, SeedWaitView, Session};

/// The garden's seeds by id, with each plot's children, each seed's inbound relations and how
/// many open seeds block it. A plot whose crown the push left out leaves its children as roots.
#[derive(Default)]
pub(crate) struct Index {
    pub(crate) by_id: HashMap<String, Arc<Seed>>,
    pub(crate) children: HashMap<String, Vec<Arc<Seed>>>,
    inbound: HashMap<String, Vec<Relation>>,
    blockers: HashMap<String, usize>,
    pub(crate) roots: Vec<Arc<Seed>>,
}

#[derive(Clone)]
pub(crate) struct Relation {
    pub(crate) label: &'static str,
    pub(crate) seed: Arc<Seed>,
}

pub(crate) fn parent_of(seed: &Seed) -> &str {
    seed.edges
        .iter()
        .find(|e| e.kind == "part-of")
        .map_or("", |e| e.to.as_str())
}

pub(crate) fn is_closed(seed: &Seed) -> bool {
    matches!(seed.status.as_str(), "harvested" | "withered")
}

pub(crate) fn is_plot(seed: &Seed) -> bool {
    seed.plot_progress.is_some()
}

pub(crate) fn has_open_work_below(seed: &Seed) -> bool {
    seed.plot_progress
        .as_ref()
        .is_some_and(|p| p.total > p.done + p.withered)
}

impl Index {
    pub(crate) fn of(seeds: &[Arc<Seed>]) -> Index {
        let mut index = Index::default();
        for seed in seeds {
            index.by_id.insert(seed.id.clone(), seed.clone());
        }
        for seed in seeds {
            let crown = parent_of(seed);
            if !crown.is_empty() && index.by_id.contains_key(crown) {
                index
                    .children
                    .entry(crown.to_owned())
                    .or_default()
                    .push(seed.clone());
            } else {
                index.roots.push(seed.clone());
            }
            for edge in &seed.edges {
                let label = match edge.kind.as_str() {
                    "blocks" => "blocked by",
                    "part-of" => "has part",
                    "discovered-from" => "discovered",
                    _ => continue,
                };
                index
                    .inbound
                    .entry(edge.to.clone())
                    .or_default()
                    .push(Relation {
                        label,
                        seed: seed.clone(),
                    });
                if edge.kind == "blocks" && !is_closed(seed) {
                    *index.blockers.entry(edge.to.clone()).or_default() += 1;
                }
            }
        }
        index
    }

    pub(crate) fn blockers(&self, id: &str) -> usize {
        self.blockers.get(id).copied().unwrap_or(0)
    }

    pub(crate) fn children_of(&self, id: &str) -> &[Arc<Seed>] {
        self.children.get(id).map_or(&[], Vec::as_slice)
    }

    pub(crate) fn relations_with(
        &self,
        seed: &Seed,
        related: Option<&[Arc<Seed>]>,
        ancestors: Option<&[Arc<Seed>]>,
    ) -> Vec<Relation> {
        let resolve = |id: &str| -> Option<Arc<Seed>> {
            self.by_id
                .get(id)
                .or_else(|| related.into_iter().flatten().find(|s| s.id == id))
                .or_else(|| ancestors.into_iter().flatten().find(|s| s.id == id))
                .cloned()
        };
        let mut rows = Vec::new();
        for edge in &seed.edges {
            let Some(other) = resolve(&edge.to) else {
                continue;
            };
            let label = match edge.kind.as_str() {
                "blocks" => "blocks",
                "part-of" => "part of",
                "discovered-from" => "discovered from",
                _ => continue,
            };
            rows.push(Relation { label, seed: other });
        }
        let mut seen_inbound: HashSet<(&'static str, String)> = HashSet::new();
        if let Some(related) = related {
            for other in related {
                for edge in &other.edges {
                    if edge.to != seed.id {
                        continue;
                    }
                    let label = match edge.kind.as_str() {
                        "blocks" => "blocked by",
                        "discovered-from" => "discovered",
                        _ => continue,
                    };
                    let resolved = self
                        .by_id
                        .get(&other.id)
                        .cloned()
                        .unwrap_or_else(|| other.clone());
                    if seen_inbound.insert((label, resolved.id.clone())) {
                        rows.push(Relation {
                            label,
                            seed: resolved,
                        });
                    }
                }
            }
        }
        if let Some(inbound) = self.inbound.get(&seed.id) {
            for rel in inbound {
                if rel.label != "has part" && seen_inbound.insert((rel.label, rel.seed.id.clone()))
                {
                    rows.push(rel.clone());
                }
            }
        }
        rows
    }

    /// The trail from the root to `id` through each seed's plot, as far up as the garden
    /// holds; a cycle stops it.
    pub(crate) fn path_to(&self, id: &str) -> Vec<String> {
        let mut path = Vec::new();
        let mut seen = HashSet::new();
        let mut cursor = self.by_id.get(id);
        while let Some(seed) = cursor {
            if !seen.insert(seed.id.clone()) {
                break;
            }
            path.insert(0, seed.id.clone());
            let parent = parent_of(seed);
            cursor = (!parent.is_empty())
                .then(|| self.by_id.get(parent))
                .flatten();
        }
        path
    }
}

/// The word a row shows beside its title for where the seed stands, and its tone.
pub(crate) fn signal(seed: &Seed, blockers: usize) -> Option<(String, &'static str)> {
    if blockers > 0 {
        return Some((format!("blocked by {blockers}"), "blocked"));
    }
    let (text, tone) = match seed.status.as_str() {
        "growing" => ("growing", "active"),
        "parked" => ("parked", "parked"),
        "withered" => ("withered", "closed"),
        "harvested" => ("done", "closed"),
        _ => return None,
    };
    Some((text.to_owned(), tone))
}

pub(crate) fn progress_words(seed: &Seed) -> String {
    let Some(p) = &seed.plot_progress else {
        return String::new();
    };
    let mut parts = vec![format!("{}/{} done", p.done, p.total)];
    for (count, word) in [
        (p.growing, "growing"),
        (p.ready, "ready"),
        (p.blocked, "blocked"),
        (p.parked, "parked"),
    ] {
        if count > 0 {
            parts.push(format!("{count} {word}"));
        }
    }
    parts.join(" · ")
}

/// The sessions' names by id, as a seed's tender and log name a session.
pub(crate) type SessionNames = HashMap<String, String>;

pub(crate) fn session_names(
    sessions: &[Session],
    harnesses: &[attn_protocol::Harness],
) -> SessionNames {
    sessions
        .iter()
        .map(|s| {
            (
                s.id.clone(),
                crate::sidebar::model::display_name(s, harnesses),
            )
        })
        .collect()
}

/// Who `reference` names: a live session by its current name, else the name the daemon gave.
pub(crate) fn who_name(reference: &str, name: &str, names: &SessionNames) -> String {
    let live = reference
        .strip_prefix("session:")
        .and_then(|id| names.get(id))
        .map(|n| n.trim())
        .filter(|n| !n.is_empty());
    if let Some(live) = live {
        return live.to_owned();
    }
    if !name.trim().is_empty() {
        return name.trim().to_owned();
    }
    reference.to_owned()
}

pub(crate) fn tender_of(seed: &Seed, names: &SessionNames) -> String {
    seed.tender
        .as_ref()
        .map(|t| who_name(&t.r#ref, &t.name, names))
        .unwrap_or_default()
}

/// The seed's checks by state, or its plot's: none when it has no check.
pub(crate) fn check_tally(seed: &Seed) -> Option<SeedCheckTally> {
    if let Some(progress) = &seed.plot_progress {
        return progress.checks.clone();
    }
    tally_of(seed.checks.iter().flatten())
}

/// The checks that are not removed, by state: none when every check is removed.
pub(crate) fn tally_of<'a>(
    checks: impl IntoIterator<Item = &'a SeedCheck>,
) -> Option<SeedCheckTally> {
    tally_states(
        checks
            .into_iter()
            .filter(|c| !c.removed)
            .map(|c| c.state.as_str()),
    )
}

pub(crate) fn tally_states<'a>(
    states: impl IntoIterator<Item = &'a str>,
) -> Option<SeedCheckTally> {
    let mut tally = SeedCheckTally::default();
    for state in states {
        tally.total += 1;
        match state {
            "reported" => tally.reported += 1,
            "confirmed" => tally.confirmed += 1,
            "rejected" => tally.rejected += 1,
            _ => {}
        }
    }
    (tally.total > 0).then_some(tally)
}

pub(crate) fn tally_sentence(tally: &SeedCheckTally) -> String {
    let mut parts = vec![format!("{} of {} confirmed", tally.confirmed, tally.total)];
    if tally.reported > 0 {
        parts.push(format!("{} to judge", tally.reported));
    }
    if tally.rejected > 0 {
        parts.push(format!("{} rejected", tally.rejected));
    }
    parts.join(" · ")
}

pub(crate) fn tally_words(tally: &SeedCheckTally) -> String {
    let mut parts = vec![format!("✓{}/{}", tally.confirmed, tally.total)];
    if tally.reported > 0 {
        parts.push(format!("{} to judge", tally.reported));
    }
    if tally.rejected > 0 {
        parts.push(format!("{} rejected", tally.rejected));
    }
    parts.join(" · ")
}

/// `owner/repo#n` and `#n` from a pull request id `host:owner/repo#n`.
pub(crate) fn pull_request_ref(id: &str) -> (String, String) {
    let pull_request = id.split_once(':').map_or(id, |(_, rest)| rest).to_owned();
    let number = pull_request
        .rfind('#')
        .map_or(pull_request.clone(), |at| pull_request[at..].to_owned());
    (pull_request, number)
}

/// What a seed's open wait waits on, as its marker shows it: the note, each watched pull
/// request by its number and the word for where it stands, each seed whose closing ends it,
/// when its deadline comes, why the agent cannot resume, and why a wake could not reach it now.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Wait {
    pub(crate) note: String,
    pub(crate) pull_requests: Vec<WatchedPullRequest>,
    pub(crate) seeds_closing: Vec<String>,
    pub(crate) deadline: String,
    pub(crate) resume_blocked: String,
    pub(crate) at_risk: String,
}

/// A pull request a waiting seed watches: its number, the word for where it stands, and its
/// name with the repository.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct WatchedPullRequest {
    pub(crate) number: String,
    pub(crate) word: String,
    pub(crate) title: String,
}

/// The seed's wait while it is open; an ended wait is not a waiting seed.
pub(crate) fn open_wait(seed: &Seed) -> Option<&SeedWaitView> {
    seed.wait.as_ref().filter(|wait| wait.ended.is_none())
}

pub(crate) fn wait_of(seed: &Seed, now_ms: i64) -> Option<Wait> {
    let wait = open_wait(seed)?;
    Some(Wait {
        note: wait.note.clone(),
        pull_requests: wait
            .pull_requests
            .iter()
            .map(|pr| {
                let (pull_request, number) = pull_request_ref(&pr.pr_id);
                let word = if pr.state == "open" && !pr.readiness_state.is_empty() {
                    &pr.readiness_state
                } else {
                    &pr.state
                };
                WatchedPullRequest {
                    title: format!("{pull_request} {word}"),
                    number,
                    word: word.clone(),
                }
            })
            .collect(),
        seeds_closing: wait
            .conditions
            .iter()
            .filter(|c| c.kind == "seed_closes")
            .map(|c| format!("{} closes", c.target))
            .collect(),
        deadline: crate::sidebar::queue::wake_time_short(Some(wait.deadline.as_str()), now_ms),
        resume_blocked: wait.resume_blocked.clone().unwrap_or_default(),
        at_risk: wait
            .check
            .as_ref()
            .filter(|c| c.state == "at_risk")
            .map(|c| c.reason.clone().unwrap_or_default())
            .unwrap_or_default(),
    })
}

impl Wait {
    /// The marker's one word, and whether the agent cannot resume or a wake could not reach it.
    pub(crate) fn word(&self) -> &'static str {
        if !self.resume_blocked.is_empty() {
            "waiting · resume blocked"
        } else if !self.at_risk.is_empty() {
            "waiting · wake at risk"
        } else {
            "waiting"
        }
    }

    /// Whether the wait needs the user: its resume is blocked or its wake is at risk.
    pub(crate) fn troubled(&self) -> bool {
        !self.resume_blocked.is_empty() || !self.at_risk.is_empty()
    }

    pub(crate) fn deadline_words(&self) -> Option<String> {
        (!self.deadline.is_empty()).then(|| format!("until {}", self.deadline))
    }

    pub(crate) fn blocked_words(&self) -> Option<String> {
        (!self.resume_blocked.is_empty())
            .then(|| format!("resume blocked: {}", self.resume_blocked))
    }

    /// What keeps the wake from the agent: a blocked resume, or else a wake at risk.
    pub(crate) fn trouble_words(&self) -> Option<String> {
        self.blocked_words().or_else(|| {
            (!self.at_risk.is_empty()).then(|| format!("wake at risk: {}", self.at_risk))
        })
    }

    /// What the seed waits on in a few words: a blocked resume, the pull requests and seeds
    /// whose closing ends it, the note's first line, or else its deadline.
    pub(crate) fn waits(&self) -> String {
        if !self.resume_blocked.is_empty() {
            return "resume blocked".into();
        }
        let conditions: Vec<String> = self
            .pull_requests
            .iter()
            .map(|pr| format!("PR {}", pr.number))
            .chain(self.seeds_closing.iter().cloned())
            .collect();
        if !conditions.is_empty() {
            return conditions.join(", ");
        }
        let note = self.note.lines().next().unwrap_or_default().trim();
        if !note.is_empty() {
            return note.to_owned();
        }
        self.deadline_words().unwrap_or_default()
    }

    /// Everything the marker stands for, one line each, for its tooltip.
    pub(crate) fn details(&self) -> String {
        (!self.note.is_empty())
            .then(|| self.note.clone())
            .into_iter()
            .chain(self.pull_requests.iter().map(|pr| pr.title.clone()))
            .chain(self.seeds_closing.iter().cloned())
            .chain(self.deadline_words())
            .chain(self.trouble_words())
            .collect::<Vec<_>>()
            .join("\n")
    }
}

/// What an armed seed waits on: the whole sentence, and the word a row has room for.
pub(crate) fn harvest_when(seed: &Seed) -> Option<(String, String)> {
    let id = seed.harvest_when.as_ref()?.pull_request.trim();
    if id.is_empty() {
        return None;
    }
    let (pull_request, number) = pull_request_ref(id);
    Some((
        format!("harvests when {pull_request} merges"),
        format!("harvests on {number}"),
    ))
}

/// How long ago `iso` was, as a row says it.
pub(crate) fn ago(iso: &str, now_ms: i64) -> String {
    crate::sidebar::queue::epoch_ms(iso).map_or_else(String::new, |at| ago_ms(at, now_ms))
}

/// How long ago the instant `at`, in milliseconds since 1970, was, as a row says it.
pub(crate) fn ago_ms(at: i64, now_ms: i64) -> String {
    let seconds = ((now_ms - at) as f64 / 1000.0).round() as i64;
    if seconds < 60 {
        "just now".into()
    } else if seconds < 3600 {
        format!("{}m ago", (seconds as f64 / 60.0).round() as i64)
    } else if seconds < 86_400 {
        format!("{}h ago", (seconds as f64 / 3600.0).round() as i64)
    } else {
        format!("{}d ago", (seconds as f64 / 86_400.0).round() as i64)
    }
}

/// How long ago `iso` was, as a compact row or card says it: now, 5m, 3h, 2d.
pub(crate) fn short_age(iso: &str, now_ms: i64) -> String {
    let Some(at) = crate::sidebar::queue::epoch_ms(iso) else {
        return String::new();
    };
    let seconds = ((now_ms - at).max(0) as f64 / 1000.0).round() as i64;
    if seconds < 60 {
        "now".into()
    } else if seconds < 3600 {
        format!("{}m", (seconds as f64 / 60.0).round() as i64)
    } else if seconds < 86_400 {
        format!("{}h", (seconds as f64 / 3600.0).round() as i64)
    } else {
        format!("{}d", (seconds as f64 / 86_400.0).round() as i64)
    }
}

/// Whether the profile `profile` has a Chief to send seeds to.
pub(crate) fn has_chief(sessions: &[Session], profile: &str) -> bool {
    sessions
        .iter()
        .any(|s| s.chief_of_staff == Some(true) && s.profile_id == profile)
}
