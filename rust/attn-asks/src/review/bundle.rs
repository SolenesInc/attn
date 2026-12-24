use std::collections::{HashMap, HashSet};

use attn_documents::fsdoc::MAX_FILE_SIZE;
use attn_git::git::{Client, FileChange};
use attn_protocol::go_values::MAX_SOCKET_FRAME_BYTES;
use attn_protocol::{
    ReviewBundle, ReviewFile, ReviewFlow, ReviewFlowGroup, ReviewFlowMessage,
    ReviewFlowParticipant, ReviewNotShown, ReviewNote, ReviewProblem, ReviewStop,
};
use attn_rt::CancelCtx;
use attn_rt::files;
use attn_rt::golang::filepath::join;
use attn_rt::golang::{json, tolerant_text};
use bstr::{BStr, BString};

use super::file::{NowError, TextFile, read_now};
use super::grammar::{
    Document, FRAME_BRIEF, FRAME_MAP, FRAME_WALKTHROUGH, Flow, Range, Stop, frontmatter, parse,
};
use super::linemap::{DIFF_BUDGET, Line, LineMap, removed, rows, unchanged, wire, with_heads};
use super::start::UNTRACKED_LIMITS;

/// The largest file that a stop shows: the size that the file view reads and writes.
pub const MAX_STOP_FILE_BYTES: u64 = MAX_FILE_SIZE;

/// Keeps a bundle inside one socket frame, with room for the document it travels beside.
pub const MAX_BUNDLE_BYTES: usize = MAX_SOCKET_FRAME_BYTES as usize - (2 << 20);

pub fn repository(text: &str) -> Option<String> {
    let meta = frontmatter(text);
    Some(meta.absolute("repository")?.value.clone())
}

/// The files that the stops name, in their order.
pub fn stop_files(text: &str) -> Vec<String> {
    let doc = parse(text);
    let Some(root) = doc.meta.absolute("repository") else {
        return Vec::new();
    };
    let mut seen = HashSet::new();
    let files = doc
        .stops
        .iter()
        .map(|stop| join(&[&root.value, &stop.path]));
    files.filter(|file| seen.insert(file.clone())).collect()
}

/// The commits that a review compares.
#[derive(Clone)]
struct Snapshot {
    root: String,
    base: Option<String>,
    head: String,
    head_line: i64,
}

/// What changed since base.
#[derive(Default)]
struct Change {
    renames: HashMap<BString, BString>,
    /// None when it could not be read, or there is no base.
    files: Option<Vec<FileChange>>,
}

/// Never fails: what is wrong with the document is told in its problems.
pub async fn resolve(ctx: &CancelCtx, client: &Client, document: &str, text: &str) -> ReviewBundle {
    let text = text.to_string();
    let mut doc = files::run(move |_| parse(&text)).await;
    let mut bundle = ReviewBundle {
        frame: FRAME_BRIEF.into(),
        ..ReviewBundle::default()
    };
    if let Some(snapshot) = read_meta(ctx, client, &mut doc, &mut bundle).await {
        let change = load_change(ctx, client, &mut doc, document, &snapshot).await;
        for at in 0..doc.stops.len() {
            let stop = StopTexts::load(ctx, client, &snapshot, &change, &doc.stops[at]).await;
            let (shown, problems) = files::outside(move |fs| stop.resolve(fs)).await;
            doc.problems.extend(problems);
            bundle.stops.extend(shown);
        }
        if let Some(changed) = &change.files {
            bundle.files = changed.iter().map(wire_file).collect();
        }
        return files::run(move |_| {
            if let Some(changed) = &change.files {
                check_coverage(&mut doc, changed);
            }
            finish(doc, bundle)
        })
        .await;
    }
    files::run(move |_| finish(doc, bundle)).await
}

async fn read_meta(
    ctx: &CancelCtx,
    client: &Client,
    doc: &mut Document,
    bundle: &mut ReviewBundle,
) -> Option<Snapshot> {
    let meta = doc.meta.clone();
    if meta.value("attn") != "review" {
        doc.problem(1, "the document does not declare `attn: review` in its frontmatter. Run `attn review start <document>` to write it.");
    }
    if let Some(frame) = meta.get("frame") {
        match frame.value.as_str() {
            FRAME_BRIEF | FRAME_WALKTHROUGH | FRAME_MAP => bundle.frame.clone_from(&frame.value),
            other => doc.problem(
                frame.line,
                format!("frame: {other} is not a frame. Use brief, walkthrough or map."),
            ),
        }
    }
    let Some(named) = meta.get("repository") else {
        doc.problem(1, "the frontmatter names no repository. Run `attn review start <document>` from the repository under review.");
        return None;
    };
    let Some(repository) = meta.absolute("repository") else {
        doc.problem(named.line, format!("repository: {} must be an absolute path. Run `attn review start <document>` from the repository under review.", named.value));
        return None;
    };
    let root = &repository.value;
    bundle.repository.clone_from(root);
    let Some(head) = meta.get("head") else {
        doc.problem(
            1,
            "the frontmatter has no head. Run `attn review start <document>` to take the snapshot.",
        );
        return None;
    };
    let commit = match client.resolve_commit(ctx, root, &head.value).await {
        Ok(commit) => commit,
        Err(err) => {
            doc.problem(head.line, format!("head: {}: {err}. Run `attn review start <document>` again to take a fresh snapshot.", head.value));
            return None;
        }
    };
    bundle.head.clone_from(&head.value);
    let mut snapshot = Snapshot {
        root: root.clone(),
        base: None,
        head: commit,
        head_line: head.line,
    };
    if let Some(base) = meta.get("base").filter(|base| !base.value.is_empty()) {
        match client.resolve_commit(ctx, root, &base.value).await {
            Ok(commit) => {
                snapshot.base = Some(commit);
                bundle.base = Some(base.value.clone());
            }
            Err(err) => doc.problem(base.line, format!("base: {}: {err}. Pass a commit with `attn review start <document> --base <commit>`.", base.value)),
        }
    }
    Some(snapshot)
}

/// The path at base of each file that was renamed until head.
pub(super) async fn base_paths(
    ctx: &CancelCtx,
    client: &Client,
    root: &str,
    base: &str,
    head: &str,
) -> attn_git::Result<HashMap<BString, BString>> {
    let changes = client.tree_changes(ctx, root, base, head).await?;
    let renamed = changes.into_iter().filter(|change| change.status == b'R');
    Ok(renamed
        .map(|change| (change.path, change.old_path))
        .collect())
}

async fn load_change(
    ctx: &CancelCtx,
    client: &Client,
    doc: &mut Document,
    document: &str,
    of: &Snapshot,
) -> Change {
    let Some(base) = &of.base else {
        return Change::default();
    };
    let renames = match base_paths(ctx, client, &of.root, base, &of.head).await {
        Ok(renames) => renames,
        Err(err) => {
            doc.problem(
                of.head_line,
                format!("the change from base to head could not be read: {err}"),
            );
            return Change::default();
        }
    };
    let changed = client.worktree_changes(ctx, &of.root, base, UNTRACKED_LIMITS);
    let files = match changed.await {
        Ok(mut files) => {
            files.retain(|file| join(&[&of.root, &tolerant_text(&file.path)]) != document);
            Some(files)
        }
        Err(err) => {
            doc.problem(
                of.head_line,
                format!("the change from base to now could not be read: {err}"),
            );
            None
        }
    };
    Change { renames, files }
}

/// A stop with the texts of its file in the two commits.
struct StopTexts {
    stop: Stop,
    root: String,
    has_base: bool,
    base: Option<TextFile>,
    head: Option<TextFile>,
}

type Told = Vec<ReviewProblem>;

impl StopTexts {
    async fn load(
        ctx: &CancelCtx,
        client: &Client,
        of: &Snapshot,
        change: &Change,
        stop: &Stop,
    ) -> StopTexts {
        let path = BStr::new(&stop.path);
        let base_path = change.renames.get(path).map_or(path, |old| BStr::new(old));
        let mut specs = vec![BString::from(format!("{}:{path}", of.head))];
        if let Some(base) = &of.base {
            specs.push([base.as_bytes(), b":", base_path].concat().into());
        }
        let texts = client.read_blobs(ctx, &of.root, &specs).await;
        let mut texts = texts.unwrap_or_default().into_iter();
        let mut next = || texts.next().flatten().map(TextFile);
        StopTexts {
            stop: stop.clone(),
            root: of.root.clone(),
            has_base: of.base.is_some(),
            head: next(),
            base: next(),
        }
    }

    fn resolve(self, fs: &files::Fs) -> (Option<ReviewStop>, Told) {
        let mut problems = Vec::new();
        let shown = self.show(fs, &mut |message: String| {
            problems.push(ReviewProblem {
                line: self.stop.line,
                message,
            });
        });
        match shown {
            Ok((mut shown, head_to_now)) => {
                self.show_notes(&mut shown, head_to_now.as_ref(), &mut problems);
                (Some(shown), problems)
            }
            Err(message) => {
                problems.push(ReviewProblem {
                    line: self.stop.line,
                    message,
                });
                (None, problems)
            }
        }
    }

    /// The stop without its notes, or why it cannot be shown.
    fn show(
        &self,
        fs: &files::Fs,
        problem: &mut dyn FnMut(String),
    ) -> Result<(ReviewStop, Option<LineMap>), String> {
        let Stop {
            line,
            path,
            from,
            to,
            ..
        } = &self.stop;
        let (from, mut to) = (*from, *to);
        let now = match read_now(fs, &join(&[&self.root, path])) {
            Ok(now) => now,
            Err(NowError::TooLarge(size)) => {
                return Err(format!(
                    "{path}: the file is {size} bytes; a stop shows files up to {MAX_STOP_FILE_BYTES} bytes. Leave it out and list it under `## Not shown`"
                ));
            }
            Err(NowError::Binary) => {
                return Err(format!(
                    "{path}: binary file; a stop shows text. List it under `## Not shown`"
                ));
            }
            Err(NowError::Other(why)) => return Err(format!("{path}: {why}")),
        };
        let head = self.head.as_ref().map(TextFile::lines);
        let base = self.base.as_ref().map(TextFile::lines);
        let (head, base) = (head.as_deref(), base.as_deref());
        let Some(presented) = head.or(base) else {
            return Err(format!(
                "{path} is in neither head nor base. Check the path, or run `attn review start <document>` again if the file is new."
            ));
        };
        let length = wire(presented.len());
        if length == 0 {
            return Err(format!(
                "{path} is empty at head, so it has no lines to show."
            ));
        }
        if to > length {
            let at = match head {
                Some(_) => "head",
                None => "base, where it was deleted",
            };
            if from > length {
                return Err(format!(
                    "the stop {path}:{from}-{to} starts past the end of the file ({length} lines at {at}). Use a range inside 1-{length}."
                ));
            }
            problem(format!(
                "the stop {path}:{from}-{to} ends past the file ({length} lines at {at}). Use {from}-{length}."
            ));
            to = length;
        }
        let mut shown = ReviewStop {
            heading_line: *line,
            path: path.clone(),
            from,
            to,
            ..ReviewStop::default()
        };
        let (first, last) = (from as usize, to as usize);
        let Some(now) = now else {
            shown.changed_since_presented = head.is_some();
            let at_base = match (head, base) {
                (Some(head), Some(base)) => LineMap::new(head, base).span(first, last),
                (None, Some(_)) => Some((first, last)),
                (_, None) => None,
            };
            if let (Some(base), Some((first, last))) = (base, at_base) {
                let lines = (first..=last).map(|line| removed(line, base[line - 1]));
                shown.rows = lines.collect();
            }
            with_heads(&mut shown.rows, base, head, None);
            return Ok((shown, None));
        };
        shown.file_hash = now.hash();
        let now = now.lines();
        let Some(head) = head else {
            return Err(format!(
                "{path} was deleted at head but exists now. Run `attn review start <document>` again to take a fresh snapshot."
            ));
        };
        let head_to_now = LineMap::new(head, &now);
        let Some((now_first, now_last)) = head_to_now.span(first, last) else {
            shown.changed_since_presented = true;
            let lines = base.unwrap_or_default().iter().enumerate();
            shown.rows = lines.map(|(at, text)| removed(at + 1, text)).collect();
            with_heads(&mut shown.rows, base, Some(head), None);
            return Ok((shown, Some(head_to_now)));
        };
        (shown.now_from, shown.now_to) = (wire(now_first), wire(now_last));
        let now_shown: &[Line] = &now[now_first - 1..now_last];
        shown.changed_since_presented = head[first - 1..last] != *now_shown;
        let too_far = |from: &str| {
            format!(
                "{path} changed too much from {from} to now to diff line by line within {DIFF_BUDGET} search steps, so part of the stop shows as one replaced block. List the file under `## Not shown` if its rows do not help."
            )
        };
        if self.has_base {
            let (lines, complete) = rows(base.unwrap_or_default(), &now, now_first, now_last);
            shown.rows = lines;
            if !complete {
                problem(too_far("base"));
            }
        } else {
            let lines = (now_first..=now_last).map(|line| unchanged(line, now[line - 1]));
            shown.rows = lines.collect();
        }
        if !head_to_now.complete {
            problem(too_far("head"));
        }
        with_heads(&mut shown.rows, base, Some(head), Some(&head_to_now));
        Ok((shown, Some(head_to_now)))
    }

    fn show_notes(&self, shown: &mut ReviewStop, now: Option<&LineMap>, problems: &mut Told) {
        for note in &self.stop.notes {
            if note.from < shown.from || note.to > shown.to {
                let range = match note.from == note.to {
                    true => note.from.to_string(),
                    false => format!("{}-{}", note.from, note.to),
                };
                let (path, from, to) = (&shown.path, shown.from, shown.to);
                problems.push(ReviewProblem {
                    line: note.line,
                    message: format!("the note L{range} is outside the stop {path}:{from}-{to}. Move it under a stop that shows those lines, or widen the range."),
                });
                continue;
            }
            let span = now.and_then(|now| now.span(note.from as usize, note.to as usize));
            let (now_from, now_to) = span.unwrap_or_default();
            shown.notes.push(ReviewNote {
                line: note.line,
                from: note.from,
                to: note.to,
                look: note.look,
                text: note.text.clone(),
                now_from: wire(now_from),
                now_to: wire(now_to),
            });
        }
    }
}

fn wire_file(change: &FileChange) -> ReviewFile {
    let status = match change.status {
        b'A' => "added",
        b'D' => "deleted",
        b'R' => "renamed",
        b'C' => "copied",
        b'T' => "type_changed",
        _ => "modified",
    };
    let is_moved = change.old_path != change.path;
    ReviewFile {
        path: tolerant_text(&change.path).into(),
        old_path: is_moved.then(|| tolerant_text(&change.old_path).into()),
        status: status.into(),
        added: change.added,
        removed: change.removed,
        binary: change.binary,
    }
}

/// Every changed file is shown by a stop or listed as not shown, by itself or by its folder.
fn check_coverage(doc: &mut Document, changed: &[FileChange]) {
    let paths: HashSet<&[u8]> = changed.iter().map(|change| &change.path[..]).collect();
    let mut accounted: HashSet<&[u8]> = doc.stops.iter().map(|stop| stop.path.as_bytes()).collect();
    let mut folders = Vec::new();
    let mut unchanged = Vec::new();
    for entry in &doc.not_shown {
        let path = entry.path.strip_suffix('/').unwrap_or(&entry.path);
        let folder = format!("{path}/");
        if paths.contains(path.as_bytes())
            || paths.iter().any(|path| path.starts_with(folder.as_bytes()))
        {
            accounted.insert(path.as_bytes());
        } else {
            unchanged.push((entry.line, entry.path.clone()));
        }
        folders.push(folder);
    }
    let is_missing = |change: &&FileChange| {
        let is_listed = |folder: &String| change.path.starts_with(folder.as_bytes());
        !accounted.contains(&change.path[..]) && !folders.iter().any(is_listed)
    };
    let missing = changed.iter().filter(is_missing);
    let missing: Vec<_> = missing.map(|change| tolerant_text(&change.path)).collect();
    for (line, path) in unchanged {
        doc.problem(
            line,
            format!("{path} is listed under Not shown but did not change since base. Remove it."),
        );
    }
    if !missing.is_empty() {
        let files = match missing.len() {
            1 => "file is",
            _ => "files are",
        };
        doc.problem(0, format!("{} changed {files} neither shown by a stop nor listed under `## Not shown`: {}. Add a stop, or list each as `- path: why it is left out`.", missing.len(), missing.join(", ")));
    }
}

/// What the document alone says, the order of the problems, and the size of it all.
fn finish(mut doc: Document, mut bundle: ReviewBundle) -> ReviewBundle {
    let flows = std::mem::take(&mut doc.flows);
    bundle.flows = flows
        .into_iter()
        .map(|flow| wire_flow(&mut doc, flow))
        .collect();
    check_frame(&mut doc, &bundle);
    let not_shown = std::mem::take(&mut doc.not_shown).into_iter();
    bundle.not_shown = not_shown
        .map(|entry| ReviewNotShown {
            line: entry.line,
            path: entry.path,
            reason: entry.reason,
        })
        .collect();
    doc.problems.sort_by_key(|problem| problem.line);
    bundle.problems = std::mem::take(&mut doc.problems);
    let size = json(&bundle).map_or(0, |written| written.len());
    if size > MAX_BUNDLE_BYTES {
        bundle.stops.clear();
        doc.problem(0, format!("the bundle is {size} bytes; a review bundle travels in one frame of at most {MAX_BUNDLE_BYTES} bytes, so no stop is shown. Split the review into several documents, or shorten its stops."));
        bundle.problems.append(&mut doc.problems);
    }
    bundle
}

fn wire_flow(doc: &mut Document, flow: Flow) -> ReviewFlow {
    let mut messages = Vec::new();
    for message in flow.messages {
        let tied = message.stop.and_then(|(line, range)| {
            let stop = stop_showing(&doc.stops, &range).map(|stop| stop.line);
            if stop.is_none() {
                let Range { path, from, to } = range;
                doc.problem(line, format!("`%% stop: {path}:{from}-{to}` names lines no stop shows. Add a stop `### {path}:{from}-{to}`, or name a range inside an existing stop of {path}."));
            }
            stop
        });
        messages.push(ReviewFlowMessage {
            line: message.line,
            from: message.from,
            to: message.to,
            arrow: message.arrow,
            text: message.text,
            note: message.note.map(|note| note.text),
            stop_line: tied,
        });
    }
    let groups = flow.groups.into_iter().map(|group| {
        let (first_message, last_message) = group.messages.unwrap_or_default();
        ReviewFlowGroup {
            line: group.line,
            kind: group.kind,
            label: group.label,
            first_message,
            last_message,
            block: group.block,
        }
    });
    let participants = flow.participants.into_iter();
    ReviewFlow {
        line: flow.line,
        drawn: !flow.is_undrawable,
        side: Some(flow.side).filter(|side| matches!(side.as_str(), "before" | "after")),
        note: flow.note.map(|note| note.text),
        groups: groups.collect(),
        participants: participants
            .map(|participant| ReviewFlowParticipant {
                id: participant.id,
                label: participant.label,
                actor: participant.is_actor,
            })
            .collect(),
        messages,
    }
}

fn stop_showing<'a>(stops: &'a [Stop], range: &Range) -> Option<&'a Stop> {
    stops
        .iter()
        .find(|stop| stop.path == range.path && stop.from <= range.from && range.to <= stop.to)
}

fn check_frame(doc: &mut Document, bundle: &ReviewBundle) {
    let line = doc.meta.get("frame").map_or(0, |frame| frame.line);
    let is_tied = |flow: &ReviewFlow| {
        flow.drawn
            && flow
                .messages
                .iter()
                .any(|message| message.stop_line.is_some())
    };
    if bundle.frame == FRAME_WALKTHROUGH && bundle.stops.is_empty() {
        doc.problem(line, "frame: walkthrough steps through the stops, and the document has none, so the review opens in brief. Add a `### path:from-to` stop, or pick brief.");
    } else if bundle.frame == FRAME_MAP && !bundle.flows.iter().any(is_tied) {
        doc.problem(line, "frame: map walks a sequence diagram's messages, and no diagram attn draws has a message with `%% stop: path:from-to` after it, so the review opens in brief. Add one, or pick walkthrough or brief.");
    }
}
