use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;
use std::time::SystemTime;

use attn_foundation::protocol::RefusedError;
use attn_foundation::who::Actor;
use attn_protocol::go_values::{
    CHECK_CONFIRMED, CHECK_OPEN, CHECK_REJECTED, CHECK_REPORTED, MAX_CHECK_SUMMARY_CHARS,
    MAX_CHECK_TEXT_CHARS, MAX_CHECKS_PER_SEED, MAX_NOTE_BYTES, REFUSAL_CONFLICT,
    REFUSAL_INVALID_INPUT, REFUSAL_LIMIT, REFUSAL_NOT_FOUND, REFUSAL_WRONG_STATE, STATUS_WITHERED,
};
use attn_rt::gojson::{from_json, is_default, to_json};
use attn_rt::golang::text::to_lower;
use attn_rt::golang::url::Url;
use attn_rt::golang::{self, quote};

use super::edges::refuse_unplanted;
use super::{
    NOTE_KIND_CHECK, Note, PlotTree, Refusable, Seed, chars, parent_of, refuse, validate_note,
};

from_json! {
    #[derive(Clone, PartialEq, Eq, serde::Serialize)]
    pub struct Check {
        pub id: String,
        pub text: String,
        /// Every seed below the plot that defines it has to prove it.
        #[serde(skip_serializing_if = "is_default")]
        pub shared: bool,
        #[serde(skip_serializing_if = "is_default")]
        pub removed: bool,
    }

    #[derive(Clone, PartialEq, serde::Serialize)]
    pub struct CheckResult {
        #[serde(skip_serializing_if = "Option::is_none")]
        pub report: Option<CheckReport>,
        #[serde(skip_serializing_if = "Option::is_none")]
        pub verdict: Option<CheckVerdict>,
        #[serde(skip_serializing_if = "is_default")]
        pub copied_hashes: BTreeMap<String, String>,
    }

    #[derive(Clone, PartialEq, serde::Serialize)]
    pub struct CheckReport {
        pub summary: String,
        pub evidence: Vec<CheckEvidence>,
        #[serde(skip_serializing_if = "is_default")]
        pub commit: String,
        #[serde(skip_serializing_if = "is_default")]
        pub detail: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        pub by: Option<Actor> as "golang::none_if_empty",
        pub at: String,
    }

    #[derive(Clone, PartialEq, Eq, serde::Serialize)]
    pub struct CheckEvidence {
        #[serde(skip_serializing_if = "is_default")]
        pub file: String,
        #[serde(skip_serializing_if = "is_default")]
        pub url: String,
        #[serde(skip_serializing_if = "is_default")]
        pub size: i64,
        #[serde(skip_serializing_if = "is_default")]
        pub modified_at: String,
    }

    #[derive(Clone, PartialEq, serde::Serialize)]
    pub struct CheckVerdict {
        pub confirmed: bool,
        #[serde(skip_serializing_if = "is_default")]
        pub reason: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        pub by: Option<Actor> as "golang::none_if_empty",
        pub at: String,
    }
}
to_json!(Check, CheckResult, CheckReport, CheckEvidence, CheckVerdict);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckVerb {
    Add,
    Edit,
    Remove,
    Restore,
    Report,
    Confirm,
    Reject,
    Uncheck,
    Reopen,
}

impl CheckVerb {
    pub const ALL: [CheckVerb; 9] = [
        CheckVerb::Add,
        CheckVerb::Edit,
        CheckVerb::Remove,
        CheckVerb::Restore,
        CheckVerb::Report,
        CheckVerb::Confirm,
        CheckVerb::Reject,
        CheckVerb::Uncheck,
        CheckVerb::Reopen,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            CheckVerb::Add => "add",
            CheckVerb::Edit => "edit",
            CheckVerb::Remove => "remove",
            CheckVerb::Restore => "restore",
            CheckVerb::Report => "report",
            CheckVerb::Confirm => "confirm",
            CheckVerb::Reject => "reject",
            CheckVerb::Uncheck => "uncheck",
            CheckVerb::Reopen => "reopen",
        }
    }

    pub fn parse(raw: &str) -> Refusable<CheckVerb> {
        let name = to_lower(raw);
        let known = CheckVerb::ALL
            .into_iter()
            .find(|verb| verb.as_str() == name.trim());
        known.ok_or_else(|| {
            let moves = CheckVerb::ALL.map(CheckVerb::as_str).join(", ");
            RefusedError::new(
                REFUSAL_INVALID_INPUT,
                format!(
                    "{} is not something a check does; the moves are {moves}",
                    quote(raw)
                ),
            )
        })
    }
}

#[derive(Debug, Clone)]
pub struct CheckMove {
    pub verb: CheckVerb,
    pub check_id: String,
    pub text: String,
    pub shared: bool,
    pub summary: String,
    pub evidence: Vec<String>,
    pub copied_hashes: BTreeMap<String, String>,
    pub commit: String,
    pub actor: Option<Actor>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckState {
    Open,
    Reported,
    Confirmed,
    Rejected,
}

impl CheckState {
    pub fn as_str(self) -> &'static str {
        match self {
            CheckState::Open => CHECK_OPEN,
            CheckState::Reported => CHECK_REPORTED,
            CheckState::Confirmed => CHECK_CONFIRMED,
            CheckState::Rejected => CHECK_REJECTED,
        }
    }
}

impl CheckResult {
    pub fn state(&self) -> CheckState {
        match &self.verdict {
            Some(verdict) if verdict.confirmed => CheckState::Confirmed,
            Some(_) => CheckState::Rejected,
            None if self.report.is_some() => CheckState::Reported,
            None => CheckState::Open,
        }
    }
}

/// A check that a seed has to prove: its own, or one that a plot above it shares.
#[derive(Debug, Clone, PartialEq)]
pub struct EffectiveCheck {
    pub check: Check,
    /// The plot that shares it, or empty for the seed's own.
    pub from: String,
    pub result: CheckResult,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SharedCheckRollup {
    pub check: Check,
    pub seeds: Vec<RollupEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RollupEntry {
    pub seed_id: String,
    pub state: CheckState,
    pub has_report: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CheckTally {
    pub total: usize,
    pub reported: usize,
    pub confirmed: usize,
    pub rejected: usize,
}

impl CheckTally {
    pub fn add(&mut self, state: CheckState) {
        self.total += 1;
        match state {
            CheckState::Open => {}
            CheckState::Reported => self.reported += 1,
            CheckState::Confirmed => self.confirmed += 1,
            CheckState::Rejected => self.rejected += 1,
        }
    }

    pub fn open(&self) -> usize {
        self.total - self.reported - self.confirmed - self.rejected
    }
}

impl std::ops::AddAssign for CheckTally {
    fn add_assign(&mut self, other: CheckTally) {
        self.total += other.total;
        self.reported += other.reported;
        self.confirmed += other.confirmed;
        self.rejected += other.rejected;
    }
}

pub const MAX_CHECK_EVIDENCE_ITEMS: usize = 100;

fn number(digits: &str) -> Option<u32> {
    let digits = Some(digits).filter(|digits| digits.bytes().all(|b| b.is_ascii_digit()));
    digits?.parse().ok()
}

pub fn validate_check_id(id: &str) -> Refusable<()> {
    let digits = id
        .strip_prefix('C')
        .filter(|digits| !digits.starts_with('0'));
    match digits.and_then(number) {
        Some(_) => Ok(()),
        None => refuse(
            REFUSAL_INVALID_INPUT,
            format!(
                "{} is not a check id: a check id is C and a number, like C1",
                quote(id)
            ),
        ),
    }
}

fn validate_check_text(id: &str, text: &str) -> Refusable<()> {
    if text.trim().is_empty() {
        return refuse(
            REFUSAL_INVALID_INPUT,
            format!("{id} needs a statement: what this seed must prove"),
        );
    }
    let length = chars(text);
    if length > MAX_CHECK_TEXT_CHARS {
        return refuse(
            REFUSAL_LIMIT,
            format!(
                "max_check_text_chars={MAX_CHECK_TEXT_CHARS}, and {id}'s statement is {length}; a check is one statement, the detail goes in the body"
            ),
        );
    }
    Ok(())
}

fn validate_check_reason(id: &str, reason: &str) -> Refusable<()> {
    let length = chars(reason);
    if length > MAX_CHECK_SUMMARY_CHARS {
        return refuse(
            REFUSAL_LIMIT,
            format!(
                "max_check_reason_chars={MAX_CHECK_SUMMARY_CHARS}, and this reason for {id} is {length}; the long version goes in a note (`{{attn seed note}}`)"
            ),
        );
    }
    Ok(())
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReportText {
    pub summary: String,
    pub detail: String,
}

/// The first line of a report is its summary, and the rest is detail.
pub fn parse_report_text(text: &str) -> Refusable<ReportText> {
    if text.len() as i64 > MAX_NOTE_BYTES {
        return refuse(
            REFUSAL_LIMIT,
            format!(
                "max_note_bytes={MAX_NOTE_BYTES}, and this report's -m is {} bytes; the detail says what a reviewer needs to judge the check, and long output goes in an --evidence file",
                text.len()
            ),
        );
    }
    let text = text.trim();
    let (summary, detail) = text.split_once('\n').unwrap_or((text, ""));
    let summary = summary.trim();
    let length = chars(summary);
    if length > MAX_CHECK_SUMMARY_CHARS {
        return refuse(
            REFUSAL_LIMIT,
            format!(
                "max_check_summary_chars={MAX_CHECK_SUMMARY_CHARS}, and this report's first line is {length}; the first line of -m is the summary `show` prints, and the lines after it are detail kept in the report's check note"
            ),
        );
    }
    Ok(ReportText {
        summary: summary.into(),
        detail: detail.trim().into(),
    })
}

/// One refusal for all the problems of a request, with the first one's reason.
fn join_problems(mut problems: Vec<RefusedError>) -> RefusedError {
    if problems.len() == 1 {
        return problems.remove(0);
    }
    let lines: Vec<String> = problems.iter().map(|err| format!("  - {err}")).collect();
    RefusedError::new(
        problems[0].refusal(),
        format!(
            "{} problems; fix each and run the same command again:\n{}",
            problems.len(),
            lines.join("\n")
        ),
    )
}

pub fn validate_check_definitions(checks: &[Check]) -> Refusable<()> {
    if checks.len() as i64 > MAX_CHECKS_PER_SEED {
        return refuse(
            REFUSAL_LIMIT,
            format!(
                "max_checks_per_seed={MAX_CHECKS_PER_SEED}, asked for {}",
                checks.len()
            ),
        );
    }
    let mut seen = HashSet::new();
    for check in checks {
        validate_check_id(&check.id)?;
        if !seen.insert(&check.id) {
            return refuse(
                REFUSAL_INVALID_INPUT,
                format!("{} is defined twice; one id names one statement", check.id),
            );
        }
        validate_check_text(&check.id, &check.text)?;
    }
    Ok(())
}

fn shared_result_key(plot_id: &str, check_id: &str) -> String {
    format!("{plot_id}/{check_id}")
}

fn result_of(seed: &Seed, key: &str) -> CheckResult {
    seed.check_results.get(key).cloned().unwrap_or_default()
}

fn active_check(effective: Vec<EffectiveCheck>, check_id: &str) -> Option<EffectiveCheck> {
    let mut effective = effective.into_iter();
    effective.find(|held| held.check.id == check_id && !held.check.removed)
}

impl PlotTree {
    pub fn copied_evidence(&self, seed_id: &str, check_id: &str) -> BTreeMap<String, String> {
        let check = active_check(self.effective_checks(seed_id), check_id);
        check
            .map(|held| held.result.copied_hashes)
            .unwrap_or_default()
    }

    /// The plots above a seed, the nearest first.
    fn ancestors(&self, id: &str) -> Vec<&Arc<Seed>> {
        let mut seen = HashSet::from([id]);
        let mut above: Vec<&Arc<Seed>> = Vec::new();
        let mut seed = self.seed(id);
        while let Some(parent) = seed.and_then(|seed| self.seed(parent_of(seed)?)) {
            if !seen.insert(&parent.id) {
                break;
            }
            above.push(parent);
            seed = Some(parent);
        }
        above
    }

    pub(super) fn root<'a>(&'a self, id: &'a str) -> &'a str {
        self.ancestors(id).last().map_or(id, |root| &root.id)
    }

    pub fn effective_checks(&self, id: &str) -> Vec<EffectiveCheck> {
        let Some(seed) = self.seed(id) else {
            return Vec::new();
        };
        let own = seed.checks.iter().filter(|check| !check.shared);
        let own = own.map(|check| EffectiveCheck {
            check: check.clone(),
            from: String::new(),
            result: result_of(seed, &check.id),
        });
        let mut effective: Vec<EffectiveCheck> = own.collect();
        if !self.leaf(id) {
            return effective;
        }
        for plot in self.ancestors(id) {
            let shared = plot.checks.iter().filter(|check| check.shared);
            effective.extend(shared.map(|check| EffectiveCheck {
                check: check.clone(),
                from: plot.id.clone(),
                result: result_of(seed, &shared_result_key(&plot.id, &check.id)),
            }));
        }
        effective
    }

    /// Each check that a plot shares, with where every leaf below it stands.
    pub fn shared_check_rollups(&self, id: &str) -> Vec<SharedCheckRollup> {
        let checks = self.seed(id).map_or(&[][..], |seed| &seed.checks);
        let shared: Vec<&Check> = checks.iter().filter(|check| check.shared).collect();
        if shared.is_empty() {
            return Vec::new();
        }
        let mut leaves = self.in_plot(id);
        leaves
            .retain(|seed| seed.id != id && seed.status != STATUS_WITHERED && self.leaf(&seed.id));
        let rollups = shared.into_iter().map(|check| {
            let key = shared_result_key(id, &check.id);
            let entries = leaves.iter().map(|leaf| {
                let result = leaf.check_results.get(&key);
                RollupEntry {
                    seed_id: leaf.id.clone(),
                    state: result.map_or(CheckState::Open, CheckResult::state),
                    has_report: result.is_some_and(|result| result.report.is_some()),
                }
            });
            SharedCheckRollup {
                check: check.clone(),
                seeds: entries.collect(),
            }
        });
        rollups.collect()
    }

    pub fn check_tally(&self, crown_id: &str) -> CheckTally {
        let mut tally = self.effective_check_tally(crown_id);
        for seed in self.descendants(crown_id) {
            if seed.status != STATUS_WITHERED {
                tally += self.effective_check_tally(&seed.id);
            }
        }
        tally
    }

    pub fn effective_check_tally(&self, id: &str) -> CheckTally {
        let mut tally = CheckTally::default();
        for held in self.effective_checks(id) {
            if !held.check.removed {
                tally.add(held.result.state());
            }
        }
        tally
    }

    /// The first of the checks whose id a seed in the plot's tree already uses, and that seed.
    pub fn used_check_id<'a>(
        &'a self,
        plot_id: &str,
        checks: impl IntoIterator<Item = &'a Check>,
    ) -> Option<(&'a str, &'a str)> {
        let mut owners: HashMap<&str, &str> = HashMap::new();
        for seed in self.in_plot(self.root(plot_id)) {
            let ids = seed.checks.iter().map(|check| &check.id[..]);
            owners.extend(ids.map(|id| (id, &seed.id[..])));
        }
        let mut checks = checks.into_iter();
        checks.find_map(|check| Some((&check.id[..], *owners.get(&check.id[..])?)))
    }

    pub fn next_check_id(&self, seed_id: &str) -> String {
        check_id_numbered(highest_check_number(self.checks_under(self.root(seed_id))) + 1)
    }

    /// Gives an id to each check that has none.
    pub fn number_checks(&self, plot_id: &str, mut checks: Vec<Check>) -> Vec<Check> {
        let there = highest_check_number(self.checks_under(self.root(plot_id)));
        let mut highest = there.max(highest_check_number(&checks));
        for check in checks.iter_mut().filter(|check| check.id.is_empty()) {
            highest += 1;
            check.id = check_id_numbered(highest);
        }
        checks
    }

    pub fn refuse_used_check_ids(&self, plot_id: &str, checks: &[Check]) -> Refusable<()> {
        let Some((check, owner)) = self.used_check_id(plot_id, checks) else {
            return Ok(());
        };
        refuse(
            REFUSAL_CONFLICT,
            format!(
                "{check} is already used by {owner} in this plot, and one id names one statement in a plot tree; the next free id is {}, or leave the id out and attn picks it",
                self.next_check_id(plot_id)
            ),
        )
    }

    pub(super) fn checks_under(&self, id: &str) -> Vec<&Check> {
        let seeds = self.in_plot(id).into_iter();
        seeds.flat_map(|seed| &seed.checks).collect()
    }
}

pub(super) fn highest_check_number<'a>(checks: impl IntoIterator<Item = &'a Check>) -> u64 {
    let numbers = checks.into_iter().filter_map(|check| {
        let digits = check.id.strip_prefix('C').unwrap_or(&check.id);
        number(digits)
    });
    numbers.max().unwrap_or(0).into()
}

pub(super) fn check_id_numbered(number: u64) -> String {
    format!("C{number}")
}

/// What proves a check: a file of the seed by its name, or an address on the web.
pub fn parse_check_evidence(raw: &str, files: &[CheckEvidence]) -> Refusable<CheckEvidence> {
    let raw = raw.trim();
    if let Some(file) = files.iter().find(|file| file.file == raw) {
        return Ok(file.clone());
    }
    let web = |url: &Url| matches!(&url.scheme[..], "http" | "https") && !url.host.is_empty();
    if Url::parse(raw).is_ok_and(|url| web(&url)) {
        return Ok(CheckEvidence {
            url: raw.into(),
            ..CheckEvidence::default()
        });
    }
    let names: Vec<&str> = files.iter().map(|file| &file.file[..]).collect();
    let inventory = match &names[..] {
        [] => "it has none yet".into(),
        names => format!("its files are {}", names.join(", ")),
    };
    refuse(
        REFUSAL_INVALID_INPUT,
        format!(
            "evidence {} is not a local file, a file on this seed, or an http(s) URL; {inventory}",
            quote(raw)
        ),
    )
}

/// What a move did, as the note about it says.
struct Done {
    headline: String,
    detail: String,
}

impl Done {
    fn new(headline: String, detail: impl Into<String>) -> Done {
        let detail = detail.into();
        Done { headline, detail }
    }
}

/// The seed after the move, and the note that records it.
pub fn apply_check_move(
    tree: &PlotTree,
    id: &str,
    asked: &CheckMove,
    files: &[CheckEvidence],
    now: SystemTime,
) -> Refusable<(Seed, Note)> {
    let Some(seed) = tree.seed(id) else {
        return refuse_unplanted(id);
    };
    let check_id = asked.check_id.trim();
    validate_check_id(check_id)?;
    let mut next = Seed::clone(seed);
    let at = golang::rfc3339(now);
    let done = match asked.verb {
        CheckVerb::Add => add_check(tree, &mut next, check_id, asked)?,
        CheckVerb::Edit | CheckVerb::Remove | CheckVerb::Restore => {
            redefine_check(&mut next, check_id, asked)?
        }
        _ => {
            let on = On {
                seed_id: &seed.id,
                check_id,
            };
            let effective = tree.effective_checks(id);
            let missing = on.not_effective(&effective);
            let Some(held) = active_check(effective, check_id) else {
                let mut problems = vec![missing];
                if asked.verb == CheckVerb::Report
                    && let Err(more) = on.report(asked, files, &at)
                {
                    problems.extend(more);
                }
                return Err(join_problems(problems));
            };
            let key = match &held.from[..] {
                "" => check_id.into(),
                plot => shared_result_key(plot, check_id),
            };
            let (result, done) = on.apply(held.result, asked, files, &at)?;
            next.check_results.remove(&key);
            if result != CheckResult::default() {
                next.check_results.insert(key, result);
            }
            done
        }
    };
    let body = match &done.detail[..] {
        "" => done.headline,
        detail => format!("{}{CHECK_NOTE_SEPARATOR}{detail}", done.headline),
    };
    validate_note(&body)?;
    let note = Note {
        seed: seed.id.clone(),
        kind: NOTE_KIND_CHECK.into(),
        body,
        author: asked.actor.clone(),
        ..Note::default()
    };
    Ok((next, note))
}

const CHECK_NOTE_SEPARATOR: &str = ": ";

pub fn check_note_headline(body: &str) -> &str {
    let headline = body.split(CHECK_NOTE_SEPARATOR).next().unwrap_or(body);
    headline.split(", ").next().unwrap_or(headline)
}

fn add_check(
    tree: &PlotTree,
    next: &mut Seed,
    check_id: &str,
    asked: &CheckMove,
) -> Refusable<Done> {
    let id = &next.id;
    if let Some(check) = next.checks.iter().find(|check| check.id == check_id) {
        let free = tree.next_check_id(id);
        return match check.removed {
            true => refuse(
                REFUSAL_WRONG_STATE,
                format!(
                    "{check_id} was removed from {id}, and a removed id is never reused so what cites it keeps its meaning; bring it back with: {{attn seed check restore {id} {check_id}}}, or leave the id out and attn picks the next free one, {free}"
                ),
            ),
            false => refuse(
                REFUSAL_CONFLICT,
                format!(
                    "{id} already defines {check_id}; change its statement with: {{attn seed check edit {id} {check_id} -m \"…\"}}, or leave the id out and attn picks the next free one, {free}"
                ),
            ),
        };
    }
    let text = asked.text.trim();
    let check = Check {
        id: check_id.into(),
        text: text.into(),
        shared: asked.shared,
        removed: false,
    };
    tree.refuse_used_check_ids(id, std::slice::from_ref(&check))?;
    validate_check_text(check_id, text)?;
    let count = next.checks.len() + 1;
    if count as i64 > MAX_CHECKS_PER_SEED {
        return refuse(
            REFUSAL_LIMIT,
            format!(
                "max_checks_per_seed={MAX_CHECKS_PER_SEED}, and this would make {count} on {id}"
            ),
        );
    }
    next.checks.push(check);
    let headline = match asked.shared {
        true => format!("{check_id} added, shared by every seed below"),
        false => format!("{check_id} added"),
    };
    Ok(Done::new(headline, text))
}

fn redefine_check(next: &mut Seed, check_id: &str, asked: &CheckMove) -> Refusable<Done> {
    let id = &next.id;
    let mut checks = next.checks.iter();
    let Some(at) = checks.position(|check| check.id == check_id) else {
        return refuse_undefined(id, check_id, &next.checks);
    };
    let check = &mut next.checks[at];
    match (asked.verb, check.removed) {
        (CheckVerb::Remove, false) => {
            check.removed = true;
            Ok(Done::new(format!("{check_id} removed"), ""))
        }
        (CheckVerb::Remove, true) => refuse(
            REFUSAL_WRONG_STATE,
            format!(
                "{check_id} is already removed from {id}; `{{attn seed check restore {id} {check_id}}}` brings it back"
            ),
        ),
        (CheckVerb::Restore, true) => {
            check.removed = false;
            Ok(Done::new(format!("{check_id} restored"), ""))
        }
        (CheckVerb::Restore, false) => refuse(
            REFUSAL_WRONG_STATE,
            format!("{check_id} is not removed from {id}, so there is nothing to restore"),
        ),
        (_, true) => refuse(
            REFUSAL_WRONG_STATE,
            format!(
                "{check_id} is removed from {id}; restore it before editing it: {{attn seed check restore {id} {check_id}}}"
            ),
        ),
        (_, false) => {
            let text = asked.text.trim();
            validate_check_text(check_id, text)?;
            let before = std::mem::replace(&mut check.text, text.into());
            let detail = format!("{text} (was: {before}; any result answered the old wording)");
            Ok(Done::new(format!("{check_id} edited"), detail))
        }
    }
}

#[derive(Clone, Copy)]
struct On<'a> {
    seed_id: &'a str,
    check_id: &'a str,
}

impl On<'_> {
    fn apply(
        self,
        mut result: CheckResult,
        asked: &CheckMove,
        files: &[CheckEvidence],
        at: &str,
    ) -> Refusable<(CheckResult, Done)> {
        let On { seed_id, check_id } = self;
        let summary = asked.summary.trim();
        let state = result.state();
        match asked.verb {
            CheckVerb::Confirm | CheckVerb::Reject => {
                let confirmed = asked.verb == CheckVerb::Confirm;
                if !confirmed && summary.is_empty() {
                    return refuse(
                        REFUSAL_INVALID_INPUT,
                        format!(
                            "a rejection says what would prove {check_id}: {{attn seed check reject {seed_id} {check_id} -m \"<what would prove it>\"}}"
                        ),
                    );
                }
                validate_check_reason(check_id, summary)?;
                result.verdict = Some(CheckVerdict {
                    confirmed,
                    reason: summary.into(),
                    by: asked.actor.clone(),
                    at: at.into(),
                });
                let mut headline = format!("{check_id} {}", result.state().as_str());
                if result.report.is_none() {
                    headline.push_str(", no report");
                }
                Ok((result, Done::new(headline, summary)))
            }
            CheckVerb::Uncheck => {
                if result.verdict.take().is_none() {
                    return refuse(
                        REFUSAL_WRONG_STATE,
                        format!(
                            "{check_id} on {seed_id} is {} and has no verdict to clear",
                            state.as_str()
                        ),
                    );
                }
                Ok((result, Done::new(format!("{check_id} unchecked"), summary)))
            }
            CheckVerb::Reopen => {
                if state == CheckState::Open {
                    return refuse(
                        REFUSAL_WRONG_STATE,
                        format!(
                            "{check_id} on {seed_id} is already open: it has no report and no verdict"
                        ),
                    );
                }
                let result = CheckResult {
                    copied_hashes: result.copied_hashes,
                    ..CheckResult::default()
                };
                Ok((result, Done::new(format!("{check_id} reopened"), summary)))
            }
            _ => {
                let (report, detail) = self.report(asked, files, at).map_err(join_problems)?;
                let mut copied_hashes = result.copied_hashes;
                copied_hashes.extend(asked.copied_hashes.clone());
                let result = CheckResult {
                    report: Some(report),
                    verdict: None,
                    copied_hashes,
                };
                Ok((result, Done::new(format!("{check_id} reported"), detail)))
            }
        }
    }

    /// The report with what the note about it says, or everything that is wrong with it.
    fn report(
        self,
        asked: &CheckMove,
        files: &[CheckEvidence],
        at: &str,
    ) -> Result<(CheckReport, String), Vec<RefusedError>> {
        let On { seed_id, check_id } = self;
        let mut problems = Vec::new();
        let text = match asked.summary.trim() {
            "" => refuse(
                REFUSAL_INVALID_INPUT,
                format!(
                    "a report says in a line what proves {check_id}: {{attn seed check report {seed_id} {check_id} -m \"<summary line>\" --evidence <file|seed-file|url>}}"
                ),
            ),
            _ => parse_report_text(&asked.summary),
        };
        let text = text.unwrap_or_else(|err| {
            problems.push(err);
            ReportText::default()
        });
        if asked.evidence.len() > MAX_CHECK_EVIDENCE_ITEMS {
            problems.push(RefusedError::new(
                REFUSAL_LIMIT,
                format!(
                    "max_check_evidence_items={MAX_CHECK_EVIDENCE_ITEMS}, asked for {}",
                    asked.evidence.len()
                ),
            ));
        }
        let mut evidence = Vec::with_capacity(asked.evidence.len());
        for cited in &asked.evidence {
            match parse_check_evidence(cited, files) {
                Ok(cited) => evidence.push(cited),
                Err(err) => problems.push(err),
            }
        }
        if !problems.is_empty() {
            return Err(problems);
        }
        let commit = asked.commit.trim();
        let mut note = text.summary.clone();
        if !evidence.is_empty() {
            let cited: Vec<String> = evidence
                .iter()
                .map(|cited| format!("{}{}", cited.file, cited.url))
                .collect();
            note.push_str(&format!(" · {}", cited.join(", ")));
        }
        if !commit.is_empty() {
            let short = &commit.as_bytes()[..commit.len().min(7)];
            note.push_str(&format!(" · @{}", golang::tolerant_text(short)));
        }
        if !text.detail.is_empty() {
            note.push_str(&format!("\n\n{}", text.detail));
        }
        let report = CheckReport {
            summary: text.summary,
            evidence,
            commit: commit.into(),
            detail: !text.detail.is_empty(),
            by: asked.actor.clone(),
            at: at.into(),
        };
        Ok((report, note))
    }

    fn not_effective(self, effective: &[EffectiveCheck]) -> RefusedError {
        let On { seed_id, check_id } = self;
        let active = effective.iter().filter(|held| !held.check.removed);
        let ids: Vec<&str> = active.map(|held| &held.check.id[..]).collect();
        let text = match &ids[..] {
            [] => format!(
                "{seed_id} has no check {check_id}; it has no checks at all. Define one with: {{attn seed check add {seed_id} -m \"<statement>\"}}"
            ),
            ids => format!(
                "{seed_id} has no check {check_id}; its checks are {}",
                ids.join(", ")
            ),
        };
        RefusedError::new(REFUSAL_NOT_FOUND, text)
    }
}

fn refuse_undefined<T>(seed_id: &str, check_id: &str, checks: &[Check]) -> Refusable<T> {
    let ids: Vec<&str> = checks.iter().map(|check| &check.id[..]).collect();
    let defined = match &ids[..] {
        [] => "it defines none".into(),
        ids => format!("it defines {}", ids.join(", ")),
    };
    refuse(
        REFUSAL_NOT_FOUND,
        format!(
            "{seed_id} defines no check {check_id}; {defined}. An inherited check is changed on the plot that shares it"
        ),
    )
}
