use std::collections::HashMap;
use std::io::{self, Write};
use std::mem;

use attn_protocol::{
    UpdateFailureReason, UpdateMachineRole, UpdateOutpostProgress, UpdateOutpostState, UpdatePhase,
    UpdateRun, UpdateStatus,
};

use crate::bridge::version_of;

const SGR_RESET: &str = "\x1b[0m";
const SGR_HEADER: &str = "\x1b[1;36m";
const SGR_OK_BOLD: &str = "\x1b[1;32m";
const SGR_OK: &str = "\x1b[32m";
const SGR_ACTIVE: &str = "\x1b[36m";
const SGR_DIM: &str = "\x1b[2m";
const SGR_WARN: &str = "\x1b[1;33m";
const SGR_ERR: &str = "\x1b[1;31m";

const ROW_COL_WIDTH: usize = 18;
const NESTED_COL_WIDTH: usize = 16;
const DEFAULT_TERM_WIDTH: usize = 80;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Style {
    color: bool,
}

impl Style {
    pub const PLAIN: Self = Self { color: false };
    pub const COLOR: Self = Self { color: true };

    pub fn detect_stdout() -> Self {
        Self::from_env(stdout_is_tty(), |name| std::env::var(name).ok())
    }

    pub fn from_env(is_tty: bool, env: impl Fn(&str) -> Option<String>) -> Self {
        if let Some(attn_color) = env("ATTN_COLOR") {
            match attn_color.as_str() {
                "always" => return Self::COLOR,
                "never" => return Self::PLAIN,
                _ => {}
            }
        }
        if env("NO_COLOR").is_some_and(|value| !value.is_empty()) {
            return Self::PLAIN;
        }
        if env("CLICOLOR_FORCE").is_some_and(|value| !value.is_empty() && value != "0") {
            return Self::COLOR;
        }
        if !is_tty {
            return Self::PLAIN;
        }
        if env("TERM").as_deref() == Some("dumb") {
            return Self::PLAIN;
        }
        if env("CLICOLOR").as_deref() == Some("0") {
            return Self::PLAIN;
        }
        Self::COLOR
    }

    pub fn enabled(self) -> bool {
        self.color
    }

    fn paint(self, sgr: &str, text: &str) -> String {
        match self.color {
            true => format!("{sgr}{text}{SGR_RESET}"),
            false => text.to_string(),
        }
    }

    pub fn header(self, text: &str) -> String {
        self.paint(SGR_HEADER, text)
    }

    pub fn ok_bold(self, text: &str) -> String {
        self.paint(SGR_OK_BOLD, text)
    }

    pub fn ok(self, text: &str) -> String {
        self.paint(SGR_OK, text)
    }

    pub fn active(self, text: &str) -> String {
        self.paint(SGR_ACTIVE, text)
    }

    pub fn dim(self, text: &str) -> String {
        self.paint(SGR_DIM, text)
    }

    pub fn warn(self, text: &str) -> String {
        self.paint(SGR_WARN, text)
    }

    pub fn err(self, text: &str) -> String {
        self.paint(SGR_ERR, text)
    }
}

pub fn stdout_is_tty() -> bool {
    unsafe { libc::isatty(libc::STDOUT_FILENO) == 1 }
}

pub fn stdout_columns() -> usize {
    let mut size: libc::winsize = unsafe { mem::zeroed() };
    if unsafe { libc::ioctl(libc::STDOUT_FILENO, libc::TIOCGWINSZ, &raw mut size) } == 0
        && size.ws_col > 0
    {
        return usize::from(size.ws_col);
    }
    DEFAULT_TERM_WIDTH
}

pub fn verbose_from_env(env: impl Fn(&str) -> Option<String>) -> bool {
    env("V").is_some_and(|value| !value.is_empty() && value != "0")
}

pub fn live_tty_from_env(is_tty: bool, env: impl Fn(&str) -> Option<String>) -> bool {
    is_tty && !verbose_from_env(&env) && env("TERM").as_deref() != Some("dumb")
}

pub fn detect_follow_mode() -> (Style, bool, bool) {
    let is_tty = stdout_is_tty();
    let get = |name: &str| std::env::var(name).ok();
    let style = Style::from_env(is_tty, get);
    let verbose = verbose_from_env(get);
    let live_tty = live_tty_from_env(is_tty, get);
    (style, live_tty, verbose)
}

fn phase_label(phase: &UpdatePhase) -> String {
    match phase {
        UpdatePhase::Preparing => "preparing".into(),
        UpdatePhase::Staging => "staging outposts".into(),
        UpdatePhase::Applying => "restarting home".into(),
        UpdatePhase::HomeRestarted => "home restarted".into(),
        UpdatePhase::Outposts => "switching outposts".into(),
        UpdatePhase::Done => "done".into(),
        UpdatePhase::Failed => "failed".into(),
        UpdatePhase::Unrecognized(raw) => raw.replace('_', " "),
    }
}

fn phase_tty_subtitle(phase: &UpdatePhase, has_home_row: bool) -> Option<String> {
    match phase {
        UpdatePhase::Preparing => Some("preparing".into()),
        UpdatePhase::Staging => Some(match has_home_row {
            true => "staging".into(),
            false => "staging outposts".into(),
        }),
        UpdatePhase::Applying => Some(match has_home_row {
            true => "applying update".into(),
            false => "restarting home".into(),
        }),
        UpdatePhase::HomeRestarted => Some("home restarted".into()),
        UpdatePhase::Outposts => Some("switching outposts".into()),
        UpdatePhase::Done | UpdatePhase::Failed => None,
        UpdatePhase::Unrecognized(raw) => Some(raw.replace('_', " ")),
    }
}

fn phase_is_terminal(phase: &UpdatePhase) -> bool {
    matches!(phase, UpdatePhase::Done | UpdatePhase::Failed)
}

pub fn status_text(status: &UpdateStatus, style: Style) -> String {
    let install = match given(&status.outpost) {
        Some(outpost) => {
            let kind = status.home_kind.as_deref().unwrap_or_default();
            format!(
                "outpost {outpost}; its home is a {} install",
                kind.replace('_', " ")
            )
        }
        None => status.kind.replace('_', " "),
    };
    let mut lines = vec![
        format!("Install:    {install}"),
        format!("Build:      {}, commit {}", status.version, status.commit),
        format!("Available:  {}", availability(status)),
        format!("Update run: {}", run_summary(status.run.as_ref(), style)),
    ];
    let rows = status.run.iter().flat_map(|run| &run.outposts);
    lines.extend(rows.map(|row| {
        aligned_row(
            2,
            ROW_COL_WIDTH,
            &row_label(row),
            &format_row_state(row, style, true),
        )
    }));
    lines.extend(given(&status.refusal).map(|text| style.warn(text)));
    lines.join("\n") + "\n"
}

fn given(text: &Option<String>) -> Option<&str> {
    text.as_deref().filter(|text| !text.is_empty())
}

fn run_summary(run: Option<&UpdateRun>, style: Style) -> String {
    let Some(run) = run else {
        return style.dim("none");
    };
    let phase = &run.phase;
    let label = phase_label(phase);
    let styled_phase = match phase {
        UpdatePhase::Done => style.ok(&label),
        UpdatePhase::Failed => style.err(&label),
        _ => style.active(&label),
    };
    match given(&run.outcome) {
        Some(outcome) => format!("{styled_phase}: {outcome}"),
        None => format!(
            "{styled_phase}, {}",
            style.dim(&format!("log at {}", run.log_path))
        ),
    }
}

fn availability(status: &UpdateStatus) -> String {
    if let Some(version) = given(&status.available_version) {
        let url = status.available_url.as_deref().unwrap_or_default();
        return format!("{version} {url}");
    }
    if let Some(why) = given(&status.check_error) {
        return format!("unknown, the last check failed: {why}");
    }
    match given(&status.checked_at) {
        Some(at) => format!("up to date, checked {at}"),
        None => "not checked".into(),
    }
}

fn row_role(row: &UpdateOutpostProgress) -> &UpdateMachineRole {
    row.role.as_ref().unwrap_or(&UpdateMachineRole::Outpost)
}

fn has_home_row(run: &UpdateRun) -> bool {
    run.outposts
        .iter()
        .any(|row| *row_role(row) == UpdateMachineRole::Home)
}

fn row_label(row: &UpdateOutpostProgress) -> String {
    match row_role(row) {
        UpdateMachineRole::Home => {
            match row.name.is_empty() || row.name.eq_ignore_ascii_case("home") {
                true => "home".into(),
                false => format!("{} (home)", row.name),
            }
        }
        UpdateMachineRole::AppMachine => match row.name.is_empty() {
            true => "app machine".into(),
            false => format!("{} (app)", row.name),
        },
        UpdateMachineRole::Outpost | UpdateMachineRole::Unrecognized(_) => row.name.clone(),
    }
}

fn single_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn with_ellipsis(step: &str) -> String {
    let clean = single_line(step);
    match clean.ends_with('…') || clean.ends_with('.') {
        true => clean,
        false => format!("{clean}…"),
    }
}

fn format_row_state(row: &UpdateOutpostProgress, style: Style, include_metadata: bool) -> String {
    let reason = row
        .reason
        .as_ref()
        .filter(|reason| !reason.as_str().is_empty());
    let detail = given(&row.detail).map(single_line);
    let detail = detail.as_deref().filter(|text| !text.is_empty());
    let build = given(&row.build)
        .map(version_of)
        .filter(|text| !text.is_empty());
    let action = given(&row.action);

    let mut out = match &row.state {
        UpdateOutpostState::Staging => match detail {
            Some(step) => style.active(&with_ellipsis(step)),
            None => style.active("staging…"),
        },
        UpdateOutpostState::Switching => {
            let mut s = style.active("switching…");
            if let Some(detail) = detail {
                s += &format!(" {}", style.dim(&format!("({detail})")));
            }
            s
        }
        UpdateOutpostState::Staged => {
            let mut s = style.ok("staged");
            if let Some(detail) = detail {
                s += &format!(": {detail}");
            }
            s
        }
        UpdateOutpostState::Done => {
            let mut s = style.ok("done");
            if let Some(detail) = detail {
                s += &format!(": {detail}");
            }
            if include_metadata && let Some(build) = build {
                s += &format!(" {}", style.dim(&format!("· {build}")));
            }
            s
        }
        UpdateOutpostState::Skipped => {
            let head = match reason {
                Some(reason) => format!("skipped ({})", reason.as_str().replace('_', " ")),
                None => "skipped".into(),
            };
            let mut s = style.warn(&head);
            if let Some(detail) = detail {
                s += &format!(": {detail}");
            }
            if let Some(action) = action {
                s += &format!("; {action}");
            }
            s
        }
        UpdateOutpostState::Failed => {
            let head = match reason {
                Some(reason) => format!("failed ({})", reason.as_str().replace('_', " ")),
                None => "failed".into(),
            };
            let mut s = style.err(&head);
            if let Some(detail) = detail {
                s += &format!(": {detail}");
            }
            if let Some(build) = build {
                s += &match reason == Some(&UpdateFailureReason::NotBack) {
                    true => format!("; switched to {build}, unconfirmed"),
                    false => format!("; build {build}"),
                };
            }
            if let Some(action) = action {
                s += &format!("; {action}");
            }
            s
        }
        UpdateOutpostState::Unrecognized(other) => {
            let mut s = other.replace('_', " ");
            if let Some(detail) = detail {
                s += &format!(": {detail}");
            }
            s
        }
    };

    if include_metadata
        && matches!(
            row.state,
            UpdateOutpostState::Staged
                | UpdateOutpostState::Done
                | UpdateOutpostState::Staging
                | UpdateOutpostState::Switching
        )
        && let Some(action) = action
    {
        out += &format!("; {action}");
    }
    out
}

fn aligned_row(indent: usize, col_width: usize, label: &str, value: &str) -> String {
    let prefix = " ".repeat(indent);
    let width = label.chars().count();
    let pad = col_width.saturating_sub(width) + 1;
    format!("{prefix}{label}{}{value}", " ".repeat(pad))
}

fn fleet_header(run: &UpdateRun) -> String {
    let ver = version_of(&run.target_build);
    match ver.is_empty() {
        true => "Updating fleet".into(),
        false => format!("Updating fleet to {ver}"),
    }
}

pub fn visible_width(line: &str) -> usize {
    let mut width = 0usize;
    let mut chars = line.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\x1b' {
            if chars.peek() == Some(&'[') {
                chars.next();
                for next in chars.by_ref() {
                    if ('@'..='~').contains(&next) {
                        break;
                    }
                }
            }
            continue;
        }
        if !ch.is_control() {
            width += 1;
        }
    }
    width
}

pub fn visual_rows_for_frame(lines: &[String], term_width: usize) -> usize {
    let cols = term_width.max(1);
    lines
        .iter()
        .flat_map(|line| line.split('\n'))
        .map(|segment| visible_width(segment).max(1).div_ceil(cols))
        .sum()
}

pub struct FollowView {
    style: Style,
    live_tty: bool,
    verbose: bool,
    term_width: usize,
    last_lines: Option<Vec<String>>,
    header_printed: bool,
    staging_announced: bool,
    home_announced: bool,
    home_restarted: bool,
    home_restarted_printed: bool,
    switching_announced: bool,
    saw_applying: bool,
    shown_rows: HashMap<String, String>,
}

impl FollowView {
    pub fn new(style: Style, live_tty: bool, verbose: bool) -> Self {
        Self::with_width(style, live_tty, verbose, DEFAULT_TERM_WIDTH)
    }

    pub fn with_width(style: Style, live_tty: bool, verbose: bool, term_width: usize) -> Self {
        Self {
            style,
            live_tty,
            verbose,
            term_width: term_width.max(1),
            last_lines: None,
            header_printed: false,
            staging_announced: false,
            home_announced: false,
            home_restarted: false,
            home_restarted_printed: false,
            switching_announced: false,
            saw_applying: false,
            shown_rows: HashMap::new(),
        }
    }

    pub fn set_term_width(&mut self, term_width: usize) {
        self.term_width = term_width.max(1);
    }

    pub fn render<W: Write>(&mut self, run: &UpdateRun, out: &mut W) -> io::Result<()> {
        let phase = &run.phase;
        self.note_home_progress(run, phase);
        match self.live_tty {
            true => self.render_tty(run, phase, out),
            false => self.render_append(run, phase, out),
        }
    }

    pub fn finish<W: Write>(&mut self, run: &UpdateRun, code: i32, out: &mut W) -> io::Result<()> {
        self.render(run, out)?;
        if code == 0 {
            let outcome = given(&run.outcome).map(str::to_string).unwrap_or_else(|| {
                let ver = version_of(&run.target_build);
                match ver.is_empty() {
                    true => "Update complete.".into(),
                    false => format!("attn is now running {ver}."),
                }
            });
            let had_issue = run.outposts.iter().any(|row| {
                matches!(
                    row.state,
                    UpdateOutpostState::Failed | UpdateOutpostState::Skipped
                )
            });
            let line = match had_issue {
                true => self.style.warn(&outcome),
                false => self.style.ok_bold(&outcome),
            };
            writeln!(out, "{line}")?;
            return Ok(());
        }

        let raw_outcome = given(&run.outcome).map(single_line);
        let outcome = raw_outcome
            .as_deref()
            .map(|text| strip_log_suffix(text, &run.log_path));
        match outcome.filter(|text| !text.is_empty()) {
            Some(outcome) => writeln!(out, "{}: {outcome}", self.style.err("Update failed"))?,
            None => writeln!(out, "{}", self.style.err("Update failed."))?,
        }
        if !self.home_restarted {
            let failed_outposts: Vec<&str> = run
                .outposts
                .iter()
                .filter(|row| {
                    !matches!(
                        row_role(row),
                        UpdateMachineRole::Home | UpdateMachineRole::AppMachine
                    )
                })
                .filter(|row| row.state == UpdateOutpostState::Failed)
                .map(|row| row.name.as_str())
                .collect();
            if !failed_outposts.is_empty() {
                let (pronoun, arg) = match failed_outposts.as_slice() {
                    [only] => ("it", (*only).to_string()),
                    many => ("them", format!("\"{}\"", many.join(" "))),
                };
                writeln!(
                    out,
                    "{} make install WITHOUT={arg}",
                    self.style.dim(&format!("To update without {pronoun}:"))
                )?;
            }
        }
        if !run.log_path.is_empty() {
            writeln!(out, "{} {}", self.style.dim("Log:"), run.log_path)?;
        }
        Ok(())
    }

    pub fn render_error<W: Write>(&self, message: &str, out: &mut W) -> io::Result<()> {
        writeln!(out, "{}", self.style.err(message))
    }

    fn note_home_progress(&mut self, run: &UpdateRun, phase: &UpdatePhase) {
        if matches!(phase, UpdatePhase::Applying) {
            self.saw_applying = true;
        }
        let any_post_restart_row = run.outposts.iter().any(|row| {
            *row_role(row) != UpdateMachineRole::Home
                && matches!(
                    row.state,
                    UpdateOutpostState::Switching | UpdateOutpostState::Done
                )
        });
        let outcome_says_running =
            given(&run.outcome).is_some_and(|text| text.starts_with("attn is now running"));
        if matches!(phase, UpdatePhase::HomeRestarted | UpdatePhase::Outposts)
            || (matches!(phase, UpdatePhase::Done)
                && (self.saw_applying || any_post_restart_row || outcome_says_running))
        {
            self.home_restarted = true;
        }
    }

    fn render_tty<W: Write>(
        &mut self,
        run: &UpdateRun,
        phase: &UpdatePhase,
        out: &mut W,
    ) -> io::Result<()> {
        let explicit_home = has_home_row(run);
        let mut lines = Vec::with_capacity(run.outposts.len() + 2);
        let title = self.style.header(&fleet_header(run));
        let header = match phase_tty_subtitle(phase, explicit_home) {
            Some(sub) => format!("{title} {}", self.style.dim(&format!("· {sub}"))),
            None => title,
        };
        lines.push(header);

        if !explicit_home {
            if self.home_restarted {
                lines.push(aligned_row(
                    2,
                    ROW_COL_WIDTH,
                    "home",
                    &self.style.ok("restarted"),
                ));
            } else if matches!(phase, UpdatePhase::Applying) {
                lines.push(aligned_row(
                    2,
                    ROW_COL_WIDTH,
                    "home",
                    &self.style.active("restarting…"),
                ));
            }
        }

        for row in &run.outposts {
            lines.push(aligned_row(
                2,
                ROW_COL_WIDTH,
                &row_label(row),
                &format_row_state(row, self.style, false),
            ));
        }

        if self.last_lines.as_deref() == Some(lines.as_slice()) {
            return Ok(());
        }
        if let Some(prev_lines) = &self.last_lines {
            let prev_rows = visual_rows_for_frame(prev_lines, self.term_width);
            write!(out, "\r\x1b[{prev_rows}A\x1b[J")?;
        }
        let frame = lines.join("\n") + "\n";
        out.write_all(frame.as_bytes())?;
        out.flush()?;
        self.last_lines = Some(lines);
        Ok(())
    }

    fn render_append<W: Write>(
        &mut self,
        run: &UpdateRun,
        phase: &UpdatePhase,
        out: &mut W,
    ) -> io::Result<()> {
        if !self.header_printed {
            if matches!(phase, UpdatePhase::Preparing)
                && version_of(&run.target_build).is_empty()
                && run.outposts.is_empty()
            {
                return Ok(());
            }
            writeln!(out, "{}", self.style.header(&fleet_header(run)))?;
            self.header_printed = true;
        }

        let explicit_home = has_home_row(run);
        let in_post_restart = self.home_restarted || matches!(phase, UpdatePhase::Outposts);

        let mut pre_rows: Vec<&UpdateOutpostProgress> = Vec::new();
        let mut post_rows: Vec<&UpdateOutpostProgress> = Vec::new();
        for row in &run.outposts {
            if !self.should_emit_append_row(row) {
                continue;
            }
            if is_staging_row(row, in_post_restart) {
                pre_rows.push(row);
            } else {
                post_rows.push(row);
            }
        }

        if matches!(phase, UpdatePhase::Staging) && !run.outposts.is_empty() {
            self.announce_staging(run, explicit_home, out)?;
        }
        if !pre_rows.is_empty() {
            self.announce_staging(run, explicit_home, out)?;
            for row in pre_rows {
                self.emit_append_row(row, out)?;
            }
        }

        let should_announce_home = !explicit_home
            && (matches!(
                phase,
                UpdatePhase::Applying | UpdatePhase::HomeRestarted | UpdatePhase::Outposts
            ) || self.home_restarted);
        if should_announce_home && !self.home_announced {
            writeln!(out, "  Restarting home")?;
            self.home_announced = true;
        }
        if !explicit_home && self.home_restarted && !self.home_restarted_printed {
            let ver = version_of(&run.target_build);
            let status = match ver.is_empty() {
                true => self.style.ok("restarted"),
                false => self.style.ok(&format!("running {ver}")),
            };
            writeln!(out, "{}", aligned_row(4, NESTED_COL_WIDTH, "home", &status))?;
            self.home_restarted_printed = true;
        }

        let switching_targets = switching_names(run);
        let entering_switching = matches!(phase, UpdatePhase::Outposts)
            || (!post_rows.is_empty() && (self.home_restarted || !explicit_home));
        if entering_switching && !switching_targets.is_empty() && !self.switching_announced {
            self.announce_switching(&switching_targets, out)?;
        }
        for row in post_rows {
            if !self.switching_announced && !explicit_home {
                let names = switching_names(run);
                if !names.is_empty() {
                    self.announce_switching(&names, out)?;
                }
            } else if explicit_home && !self.staging_announced && !phase_is_terminal(phase) {
                self.announce_staging(run, true, out)?;
            }
            self.emit_append_row(row, out)?;
        }

        out.flush()
    }

    fn announce_staging<W: Write>(
        &mut self,
        run: &UpdateRun,
        explicit_home: bool,
        out: &mut W,
    ) -> io::Result<()> {
        if self.staging_announced {
            return Ok(());
        }
        self.staging_announced = true;
        if explicit_home {
            writeln!(out, "  Staging home")?;
        } else {
            let names: Vec<&str> = run.outposts.iter().map(|row| row.name.as_str()).collect();
            match names.is_empty() {
                true => writeln!(out, "  Staging outposts")?,
                false => writeln!(
                    out,
                    "  Staging outposts {}",
                    self.style.dim(&format!("({})", names.join(", ")))
                )?,
            }
        }
        Ok(())
    }

    fn announce_switching<W: Write>(&mut self, names: &[&str], out: &mut W) -> io::Result<()> {
        if self.switching_announced {
            return Ok(());
        }
        self.switching_announced = true;
        writeln!(
            out,
            "  Switching outposts {}",
            self.style.dim(&format!("({})", names.join(", ")))
        )
    }

    fn should_emit_append_row(&self, row: &UpdateOutpostProgress) -> bool {
        let eligible = match row.state {
            UpdateOutpostState::Staged
            | UpdateOutpostState::Done
            | UpdateOutpostState::Skipped
            | UpdateOutpostState::Failed => true,
            UpdateOutpostState::Staging => {
                self.verbose || matches!(given(&row.detail), Some("building" | "downloading"))
            }
            UpdateOutpostState::Switching | UpdateOutpostState::Unrecognized(_) => self.verbose,
        };
        if !eligible {
            return false;
        }
        let line = aligned_row(
            4,
            NESTED_COL_WIDTH,
            &row_label(row),
            &format_row_state(row, self.style, false),
        );
        self.shown_rows.get(&row.id).map(String::as_str) != Some(line.as_str())
    }

    fn emit_append_row<W: Write>(
        &mut self,
        row: &UpdateOutpostProgress,
        out: &mut W,
    ) -> io::Result<()> {
        let line = aligned_row(
            4,
            NESTED_COL_WIDTH,
            &row_label(row),
            &format_row_state(row, self.style, false),
        );
        if self.shown_rows.get(&row.id).map(String::as_str) == Some(line.as_str()) {
            return Ok(());
        }
        writeln!(out, "{line}")?;
        self.shown_rows.insert(row.id.clone(), line);
        Ok(())
    }
}

fn strip_log_suffix<'a>(outcome: &'a str, log_path: &str) -> &'a str {
    if log_path.is_empty() {
        return outcome;
    }
    let with_dot = format!(". Log: {log_path}");
    if let Some(prefix) = outcome.strip_suffix(&with_dot) {
        return prefix;
    }
    let plain = format!(" Log: {log_path}");
    if let Some(prefix) = outcome.strip_suffix(&plain) {
        return prefix;
    }
    outcome
}

fn is_staging_row(row: &UpdateOutpostProgress, in_post_restart: bool) -> bool {
    match row.state {
        UpdateOutpostState::Staging | UpdateOutpostState::Staged | UpdateOutpostState::Skipped => {
            true
        }
        UpdateOutpostState::Failed | UpdateOutpostState::Unrecognized(_) => !in_post_restart,
        UpdateOutpostState::Switching | UpdateOutpostState::Done => false,
    }
}

fn switching_names(run: &UpdateRun) -> Vec<&str> {
    run.outposts
        .iter()
        .filter(|row| {
            !matches!(
                row_role(row),
                UpdateMachineRole::Home | UpdateMachineRole::AppMachine
            )
        })
        .filter(|row| {
            matches!(
                row.state,
                UpdateOutpostState::Staged
                    | UpdateOutpostState::Switching
                    | UpdateOutpostState::Done
                    | UpdateOutpostState::Failed
            )
        })
        .map(|row| row.name.as_str())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env_map<'a>(pairs: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
        move |key| {
            pairs
                .iter()
                .find(|(k, _)| *k == key)
                .map(|(_, v)| (*v).to_string())
        }
    }

    fn outpost(id: &str, name: &str, state: &str) -> UpdateOutpostProgress {
        UpdateOutpostProgress {
            id: id.into(),
            name: name.into(),
            role: Some(UpdateMachineRole::Outpost),
            state: UpdateOutpostState::from_wire(state),
            ..Default::default()
        }
    }

    fn run(phase: &str, outposts: Vec<UpdateOutpostProgress>) -> UpdateRun {
        UpdateRun {
            id: "run-1".into(),
            target_build: "0.20.0 (source deadbeef)".into(),
            install_kind: "source".into(),
            log_path: "/tmp/update.log".into(),
            phase: UpdatePhase::from_wire(phase),
            outposts,
            ..Default::default()
        }
    }

    fn assert_in_order(haystack: &str, needles: &[&str]) {
        let mut cursor = 0usize;
        for needle in needles {
            let rel = haystack[cursor..].find(needle).unwrap_or_else(|| {
                panic!("missing {needle:?} after byte {cursor} in:\n{haystack}")
            });
            cursor += rel + needle.len();
        }
    }

    #[test]
    fn style_color_policy_and_sgr_contract() {
        let cases: &[(bool, &[(&str, &str)], bool)] = &[
            (true, &[], true),
            (false, &[], false),
            (true, &[("NO_COLOR", "1")], false),
            (true, &[("NO_COLOR", "")], true),
            (true, &[("CLICOLOR", "0")], false),
            (true, &[("CLICOLOR", "1")], true),
            (true, &[("TERM", "dumb")], false),
            (true, &[("ATTN_COLOR", "never")], false),
            (false, &[("CLICOLOR_FORCE", "1")], true),
            (false, &[("CLICOLOR_FORCE", "0")], false),
            (false, &[("CLICOLOR_FORCE", "1"), ("NO_COLOR", "1")], false),
            (false, &[("ATTN_COLOR", "always")], true),
            (false, &[("ATTN_COLOR", "always"), ("NO_COLOR", "1")], true),
            (true, &[("ATTN_COLOR", "always"), ("TERM", "dumb")], true),
        ];
        for (is_tty, env, want) in cases {
            assert_eq!(
                Style::from_env(*is_tty, env_map(env)).enabled(),
                *want,
                "tty={is_tty} env={env:?}"
            );
        }

        assert!(!live_tty_from_env(true, env_map(&[("V", "1")])));
        assert!(!live_tty_from_env(true, env_map(&[("TERM", "dumb")])));
        assert!(!live_tty_from_env(false, env_map(&[])));
        assert!(live_tty_from_env(true, env_map(&[("V", "0")])));
        assert!(live_tty_from_env(true, env_map(&[])));

        assert_eq!(Style::COLOR.header("H"), "\x1b[1;36mH\x1b[0m");
        assert_eq!(Style::COLOR.ok_bold("B"), "\x1b[1;32mB\x1b[0m");
        assert_eq!(Style::COLOR.ok("G"), "\x1b[32mG\x1b[0m");
        assert_eq!(Style::COLOR.active("A"), "\x1b[36mA\x1b[0m");
        assert_eq!(Style::COLOR.dim("D"), "\x1b[2mD\x1b[0m");
        assert_eq!(Style::COLOR.warn("W"), "\x1b[1;33mW\x1b[0m");
        assert_eq!(Style::COLOR.err("E"), "\x1b[1;31mE\x1b[0m");
        assert!(!Style::PLAIN.header("H").contains('\x1b'));
        assert!(!Style::PLAIN.err("E").contains('\x1b'));
    }

    #[test]
    fn visible_width_and_visual_rows_table() {
        let width_cases = [
            ("", 0),
            ("plain", 5),
            (
                "\x1b[1;36mUpdating fleet\x1b[0m \x1b[2m· staging…\x1b[0m",
                25,
            ),
            ("\x1b[32m✓\x1b[0m done", 6),
            ("\x1b[2Jhello\r", 5),
        ];
        for (input, want) in width_cases {
            assert_eq!(visible_width(input), want, "input={input:?}");
        }

        let row_cases: &[(&[&str], usize, usize)] = &[
            (&[""], 80, 1),
            (&["12345"], 5, 1),
            (&["123456"], 5, 2),
            (&["1234567890"], 5, 2),
            (&["12345678901"], 5, 3),
            (&["\x1b[1;36m12345\x1b[0m"], 5, 1),
            (&["abc\ndefghi"], 5, 3),
            (&["ab"], 0, 2),
        ];
        for (lines, width, want) in row_cases {
            let owned: Vec<String> = lines.iter().map(|s| (*s).to_string()).collect();
            assert_eq!(
                visual_rows_for_frame(&owned, *width),
                *want,
                "lines={lines:?} width={width}"
            );
        }
    }

    #[test]
    fn non_tty_phase_and_row_ordering_and_milestones() {
        let mut view = FollowView::new(Style::PLAIN, false, false);
        let mut out = Vec::new();

        let mut prep = run("preparing", vec![]);
        prep.target_build.clear();
        view.render(&prep, &mut out).unwrap();
        assert!(
            out.is_empty(),
            "preparing without target_build must defer header"
        );

        let mut lynx = outpost("1", "lynx", "staging");
        lynx.detail = Some("sending".into());
        let mut oma = outpost("2", "oma", "staging");
        oma.detail = Some("verifying".into());
        let mut sand = outpost("3", "ai-sandbox", "staging");
        sand.detail = Some("building".into());
        view.render(
            &run("staging", vec![sand.clone(), lynx.clone(), oma.clone()]),
            &mut out,
        )
        .unwrap();

        lynx.state = UpdateOutpostState::Staged;
        lynx.detail = None;
        oma.state = UpdateOutpostState::Staged;
        oma.detail = None;
        sand.state = UpdateOutpostState::Staged;
        sand.detail = None;
        view.render(
            &run("applying", vec![sand.clone(), lynx.clone(), oma.clone()]),
            &mut out,
        )
        .unwrap();

        lynx.state = UpdateOutpostState::Done;
        oma.state = UpdateOutpostState::Switching;
        sand.state = UpdateOutpostState::Switching;
        view.render(
            &run("outposts", vec![sand.clone(), lynx.clone(), oma.clone()]),
            &mut out,
        )
        .unwrap();

        oma.state = UpdateOutpostState::Done;
        sand.state = UpdateOutpostState::Done;
        let mut done = run("done", vec![sand, lynx, oma]);
        done.outcome = Some("attn is now running 0.20.0.".into());
        view.finish(&done, 0, &mut out).unwrap();

        let text = String::from_utf8(out).unwrap();
        assert!(
            !text.contains('\x1b'),
            "non-TTY plain emitted ANSI: {text:?}"
        );
        assert!(
            !text.contains("sending"),
            "transient sending leaked: {text}"
        );
        assert!(
            !text.contains("verifying"),
            "transient verifying leaked: {text}"
        );
        assert!(
            !text.contains("switching…"),
            "transient switching leaked: {text}"
        );
        assert_in_order(
            &text,
            &[
                "Updating fleet to 0.20.0",
                "Staging outposts",
                "ai-sandbox",
                "building",
                "staged",
                "Restarting home",
                "running 0.20.0",
                "Switching outposts",
                "done",
                "attn is now running 0.20.0.",
            ],
        );
        let restart_at = text.find("Restarting home").unwrap();
        assert_eq!(
            text[..restart_at].matches("staged").count(),
            3,
            "all three staged rows must flush before Restarting home:\n{text}"
        );
    }

    #[test]
    fn non_tty_verbose_emits_sub_steps_in_order() {
        let mut view = FollowView::new(Style::PLAIN, false, true);
        let mut out = Vec::new();

        let mut box_row = outpost("1", "lynx", "staging");
        for step in ["connecting", "sending", "verifying"] {
            box_row.detail = Some(step.into());
            view.render(&run("staging", vec![box_row.clone()]), &mut out)
                .unwrap();
        }
        box_row.state = UpdateOutpostState::Staged;
        box_row.detail = None;
        view.render(&run("applying", vec![box_row.clone()]), &mut out)
            .unwrap();

        box_row.state = UpdateOutpostState::Switching;
        view.render(&run("outposts", vec![box_row.clone()]), &mut out)
            .unwrap();

        box_row.state = UpdateOutpostState::Done;
        let mut done = run("done", vec![box_row]);
        done.outcome = Some("attn is now running 0.20.0.".into());
        view.finish(&done, 0, &mut out).unwrap();

        let text = String::from_utf8(out).unwrap();
        assert_in_order(
            &text,
            &[
                "Staging outposts",
                "connecting",
                "sending",
                "verifying",
                "staged",
                "Restarting home",
                "Switching outposts",
                "switching",
                "done",
            ],
        );
    }

    #[test]
    fn non_tty_failure_skipped_and_unreachable_home_paths() {
        let mut fail_view = FollowView::new(Style::PLAIN, false, false);
        let mut fail_out = Vec::new();
        let sand = outpost("1", "ai-sandbox", "staged");
        let mut lynx = outpost("2", "lynx", "failed");
        lynx.reason = Some(UpdateFailureReason::Refused);
        lynx.detail = Some("build signature mismatch".into());
        lynx.action = Some("Update outpost".into());
        let mut failed = run("failed", vec![sand, lynx]);
        failed.outcome = Some(
            "could not stage lynx: build signature mismatch. attn did not restart. Log: /tmp/update.log"
                .into(),
        );
        fail_view.finish(&failed, 1, &mut fail_out).unwrap();
        let fail_text = String::from_utf8(fail_out).unwrap();
        assert_in_order(
            &fail_text,
            &[
                "Staging outposts",
                "failed (refused): build signature mismatch; Update outpost",
                "Update failed:",
                "WITHOUT=lynx",
                "Log: /tmp/update.log",
            ],
        );
        assert_eq!(
            fail_text.matches("/tmp/update.log").count(),
            1,
            "{fail_text}"
        );
        assert!(!fail_text.contains("Restarting home"), "{fail_text}");

        let mut skip_view = FollowView::new(Style::PLAIN, false, false);
        let mut skip_out = Vec::new();
        let mut skipped = outpost("1", "outpost", "skipped");
        skipped.detail = Some("Left out of this update.".into());
        skipped.action = Some("Update outpost".into());
        skip_view
            .render(&run("staging", vec![skipped.clone()]), &mut skip_out)
            .unwrap();
        let mut skip_done = run("done", vec![skipped]);
        skip_done.outcome = Some("attn is now running 0.20.0.".into());
        skip_view.finish(&skip_done, 0, &mut skip_out).unwrap();
        let skip_text = String::from_utf8(skip_out).unwrap();
        assert!(!skip_text.contains("Switching outposts"), "{skip_text}");
        assert_in_order(
            &skip_text,
            &[
                "skipped: Left out of this update.; Update outpost",
                "Restarting home",
                "running 0.20.0",
            ],
        );

        let mut away_view = FollowView::new(Style::PLAIN, false, false);
        let mut away_out = Vec::new();
        let home = UpdateOutpostProgress {
            id: "m-home".into(),
            name: "home".into(),
            role: Some(UpdateMachineRole::Home),
            state: UpdateOutpostState::Skipped,
            reason: Some(UpdateFailureReason::Unreachable),
            detail: Some("Unreachable: ssh refused".into()),
            ..Default::default()
        };
        let mut away_done = run("done", vec![home]);
        away_done.outcome = Some("attn is now running 0.20.0.".into());
        away_view.finish(&away_done, 0, &mut away_out).unwrap();
        let away_text = String::from_utf8(away_out).unwrap();
        assert!(!away_text.contains("Restarting home"), "{away_text}");
        assert_in_order(&away_text, &["Staging home", "skipped (unreachable)"]);
    }

    #[test]
    fn tty_live_view_cursor_up_redraw_and_narrow_width() {
        for term_width in [80usize, 30usize] {
            let mut view = FollowView::with_width(Style::COLOR, true, false, term_width);
            let mut out = Vec::new();

            let mut lynx = outpost("1", "lynx", "staging");
            lynx.detail = Some("sending binaries to outpost".into());
            let mut oma = outpost("2", "oma", "staging");
            oma.detail = Some("verifying".into());
            let frame1 = run("staging", vec![lynx.clone(), oma.clone()]);
            view.render(&frame1, &mut out).unwrap();
            let first_bytes = out.clone();
            let first_text = String::from_utf8(first_bytes.clone()).unwrap();
            let first_lines: Vec<String> = first_text.lines().map(str::to_string).collect();
            let rows_after_first = visual_rows_for_frame(&first_lines, term_width);

            view.render(&frame1, &mut out).unwrap();
            assert_eq!(
                out.len(),
                first_bytes.len(),
                "unchanged poll must not redraw"
            );

            lynx.state = UpdateOutpostState::Switching;
            lynx.detail = None;
            oma.state = UpdateOutpostState::Done;
            oma.detail = None;
            let before_frame2 = out.len();
            view.render(&run("outposts", vec![lynx.clone(), oma.clone()]), &mut out)
                .unwrap();
            let frame2_delta = String::from_utf8(out[before_frame2..].to_vec()).unwrap();
            let expect_up1 = format!("\r\x1b[{rows_after_first}A\x1b[J");
            assert!(
                frame2_delta.starts_with(&expect_up1),
                "width={term_width}: expected {expect_up1:?}, got {frame2_delta:?}"
            );
            let frame2_body = frame2_delta.strip_prefix(&expect_up1).unwrap();
            let frame2_lines: Vec<String> = frame2_body.lines().map(str::to_string).collect();
            let rows_after_second = visual_rows_for_frame(&frame2_lines, term_width);

            lynx.state = UpdateOutpostState::Done;
            let mut done = run("done", vec![lynx, oma]);
            done.outcome = Some("attn is now running 0.20.0.".into());
            let before_final = out.len();
            view.finish(&done, 0, &mut out).unwrap();
            let final_delta = String::from_utf8(out[before_final..].to_vec()).unwrap();
            let expect_up2 = format!("\r\x1b[{rows_after_second}A\x1b[J");
            assert!(
                final_delta.starts_with(&expect_up2),
                "width={term_width}: expected {expect_up2:?}, got {final_delta:?}"
            );
            assert!(
                !final_delta.contains("switching outposts"),
                "settled header must drop active phase subtitle: {final_delta:?}"
            );
            assert!(final_delta.contains("attn is now running 0.20.0."));
        }

        let mut resize_view = FollowView::with_width(Style::COLOR, true, false, 80);
        let mut resize_out = Vec::new();
        let mut lynx = outpost("1", "lynx", "staging");
        lynx.detail = Some("sending binaries to outpost".into());
        let mut oma = outpost("2", "oma", "skipped");
        oma.reason = Some(UpdateFailureReason::Unreachable);
        oma.detail = Some("ssh refused".into());
        oma.action = Some("Update outpost".into());
        resize_view
            .render(
                &run("staging", vec![lynx.clone(), oma.clone()]),
                &mut resize_out,
            )
            .unwrap();
        let wide_text = String::from_utf8(resize_out.clone()).unwrap();
        assert!(wide_text.contains("; Update outpost"), "{wide_text}");
        let wide_lines: Vec<String> = wide_text.lines().map(str::to_string).collect();
        let rows_at_80 = visual_rows_for_frame(&wide_lines, 80);
        let rows_at_30 = visual_rows_for_frame(&wide_lines, 30);
        assert!(
            rows_at_30 > rows_at_80,
            "narrowing 80 -> 30 must increase visual rows ({rows_at_80} -> {rows_at_30})"
        );

        resize_view.set_term_width(30);
        lynx.state = UpdateOutpostState::Failed;
        lynx.reason = Some(UpdateFailureReason::Refused);
        lynx.detail = Some("build signature mismatch".into());
        lynx.action = Some("Update outpost".into());
        let before_redraw = resize_out.len();
        let mut failed = run("failed", vec![lynx, oma]);
        failed.outcome = Some("could not stage lynx: build signature mismatch.".into());
        resize_view.finish(&failed, 1, &mut resize_out).unwrap();
        let redraw_delta = String::from_utf8(resize_out[before_redraw..].to_vec()).unwrap();
        let expect_narrow_up = format!("\r\x1b[{rows_at_30}A\x1b[J");
        assert!(
            redraw_delta.starts_with(&expect_narrow_up),
            "expected cursor-up by {rows_at_30} (at 30 cols, not {rows_at_80} at 80 cols), got {redraw_delta:?}"
        );
        assert!(
            redraw_delta.contains("build signature mismatch; Update outpost"),
            "failed row in TTY view must include action: {redraw_delta:?}"
        );
        assert!(
            redraw_delta.contains("ssh refused; Update outpost"),
            "skipped row in TTY view must include action: {redraw_delta:?}"
        );
    }

    #[test]
    fn status_text_replaces_raw_phase_and_double_colons_while_preserving_metadata() {
        let mut home = UpdateOutpostProgress {
            id: "m-home".into(),
            name: "savannah".into(),
            role: Some(UpdateMachineRole::Home),
            state: UpdateOutpostState::Failed,
            reason: Some(UpdateFailureReason::Refused),
            detail: Some("database is newer".into()),
            build: Some("0.21.0 (source cafe1234)".into()),
            action: Some("Update".into()),
        };
        let mut box_row = outpost("m-box", "ai-sandbox", "staging");
        box_row.detail = Some("connecting".into());

        let status = UpdateStatus {
            kind: "source".into(),
            version: "0.20.0".into(),
            commit: "abc1234".into(),
            checked_at: Some("2026-12-30T15:00:00Z".into()),
            run: Some(UpdateRun {
                id: "run-9".into(),
                target_build: "0.20.0 (source abc1234)".into(),
                install_kind: "home".into(),
                log_path: "/tmp/run.log".into(),
                phase: UpdatePhase::HomeRestarted,
                outposts: vec![home.clone(), box_row],
                ..Default::default()
            }),
            ..Default::default()
        };

        let plain = status_text(&status, Style::PLAIN);
        assert!(!plain.contains('\x1b'));
        assert!(
            !plain.contains("home_restarted"),
            "raw phase leaked: {plain}"
        );
        assert!(
            !plain.contains("staging: connecting"),
            "double colon leaked: {plain}"
        );
        assert!(
            !plain.contains("outpost     "),
            "old role padding leaked: {plain}"
        );
        assert!(plain.contains("home restarted"));
        assert!(plain.contains("savannah (home)"));
        assert!(plain.contains("failed (refused): database is newer; build 0.21.0; Update"));
        assert!(plain.contains("connecting…"));

        home.reason = Some(UpdateFailureReason::NotBack);
        home.detail = Some("did not reconnect".into());
        home.action = Some("Update outpost".into());
        let mut status2 = status;
        status2.run.as_mut().unwrap().outposts = vec![home];
        let plain2 = status_text(&status2, Style::PLAIN);
        assert!(plain2.contains(
            "failed (not back): did not reconnect; switched to 0.21.0, unconfirmed; Update outpost"
        ));
    }
}
