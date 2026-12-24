use attn_documents::fsdoc::{MAX_FILE_SIZE, Store, Written};
use attn_git::git::Client;
use attn_protocol::go_values::MAX_SOCKET_FRAME_BYTES;
use attn_protocol::{
    ReviewEditMessage, ReviewEditResultMessage, ReviewFileResultMessage, ReviewRow,
    ReviewSearchHit, ReviewSearchResultMessage,
};
use attn_rt::CancelCtx;
use attn_rt::files::{self, Fs};
use attn_rt::golang::filepath::{clean, is_local, join};
use attn_rt::golang::text::{PathError, to_lower};
use attn_rt::golang::{json, tolerant_text};
use bstr::{BStr, BString};
use sha2::{Digest, Sha256};

use super::bundle::{MAX_STOP_FILE_BYTES, base_paths};
use super::grammar::frontmatter;
use super::linemap::{DIFF_BUDGET, Line, LineMap, rows, unchanged, with_heads};
use crate::disk;

/// Keeps a file's rows inside one socket frame.
pub const MAX_FILE_ROWS_BYTES: usize = MAX_SOCKET_FRAME_BYTES as usize - (1 << 20);

/// A name or a word common across the repository matches thousands of lines, and the list is for picking one, so it stops
/// early and says so. A specific name matched fewer than 10 lines across attn.
pub const MAX_SEARCH_FILES: usize = 200;
pub const MAX_SEARCH_HITS: usize = 500;
pub const MAX_SEARCH_HITS_IN_FILE: usize = 20;
/// A hit shows about 80 characters, and attn's longest hit for common words was 8,889 bytes beside a 92 KB generated
/// line, so a hit carries the part of its line around the match.
pub const MAX_SEARCH_HIT_BYTES: usize = 512;

const NO_REPOSITORY: &str = "the review names no absolute repository in its frontmatter. Run `attn review start <document>` from the repository under review";

pub(super) struct TextFile(pub(super) Vec<u8>);

impl TextFile {
    pub(super) fn lines(&self) -> Vec<Line<'_>> {
        match &self.0[..] {
            b"" => Vec::new(),
            text => {
                let text = text.strip_suffix(b"\n").unwrap_or(text);
                text.split(|&byte| byte == b'\n').collect()
            }
        }
    }

    pub(super) fn hash(&self) -> String {
        let sum = Sha256::digest(&self.0);
        sum.iter().map(|byte| format!("{byte:02x}")).collect()
    }
}

pub(super) enum NowError {
    TooLarge(u64),
    Binary,
    Other(String),
}

impl std::fmt::Display for NowError {
    fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            NowError::TooLarge(size) => write!(
                to,
                "the file is {size} bytes; attn shows files up to {MAX_STOP_FILE_BYTES} bytes"
            ),
            NowError::Binary => to.write_str("binary file; attn shows text"),
            NowError::Other(why) => to.write_str(why),
        }
    }
}

/// None when there is no file.
pub(super) fn read_now(fs: &Fs, path: &str) -> Result<Option<TextFile>, NowError> {
    let info = match fs.metadata(path) {
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(err) => {
            let err = PathError::new("stat", path, err);
            return Err(NowError::Other(err.to_string()));
        }
        Ok(info) => info,
    };
    if !info.is_file() {
        return Err(NowError::Other("not a regular file".into()));
    }
    if info.len() > MAX_STOP_FILE_BYTES {
        return Err(NowError::TooLarge(info.len()));
    }
    let content = disk::read(fs, path).map_err(|err| NowError::Other(err.to_string()))?;
    if content.contains(&0) {
        return Err(NowError::Binary);
    }
    Ok(Some(TextFile(content)))
}

struct Repository {
    root: String,
    base: Option<String>,
    head: Option<String>,
}

impl Repository {
    async fn open(ctx: &CancelCtx, client: &Client, text: &str) -> Result<Repository, String> {
        let meta = frontmatter(text);
        let Some(root) = meta.absolute("repository") else {
            return Err(NO_REPOSITORY.into());
        };
        let mut repo = Repository {
            root: root.value.clone(),
            base: None,
            head: None,
        };
        let (head, base) = (meta.value("head"), meta.value("base"));
        if !head.is_empty() {
            let commit = client.resolve_commit(ctx, &repo.root, head).await;
            repo.head = Some(commit.map_err(|err| format!("head: {head}: {err}. Run `attn review start <document>` again to take a fresh snapshot"))?);
        }
        if !base.is_empty() {
            if repo.head.is_none() {
                return Err("the review has no head in its frontmatter. Run `attn review start <document>` to take the snapshot".into());
            }
            let commit = client.resolve_commit(ctx, &repo.root, base).await;
            repo.base = Some(commit.map_err(|err| format!("base: {base}: {err}"))?);
        }
        Ok(repo)
    }

    async fn head_text(&self, ctx: &CancelCtx, client: &Client, path: &str) -> Option<TextFile> {
        let head = self.head.as_ref()?;
        self.text(ctx, client, head, BStr::new(path)).await
    }

    async fn base_text(
        &self,
        ctx: &CancelCtx,
        client: &Client,
        path: &str,
    ) -> Result<Option<TextFile>, String> {
        let (Some(base), Some(head)) = (&self.base, &self.head) else {
            return Ok(None);
        };
        let renames = base_paths(ctx, client, &self.root, base, head).await;
        let renames = renames
            .map_err(|err| format!("the change from base to head could not be read: {err}"))?;
        let path = BStr::new(path);
        let path = renames.get(path).map_or(path, |old| BStr::new(old));
        Ok(self.text(ctx, client, base, path).await)
    }

    async fn text(
        &self,
        ctx: &CancelCtx,
        client: &Client,
        commit: &str,
        path: &BStr,
    ) -> Option<TextFile> {
        let spec = BString::from([commit.as_bytes(), b":", path].concat());
        let blobs = client.read_blobs(ctx, &self.root, &[spec]).await;
        blobs.ok()?.pop()?.map(TextFile)
    }
}

/// Where a path of the review's repository is.
fn local(root: &str, path: &str) -> Result<String, String> {
    if !is_local(path) {
        return Err(format!(
            "{path} is not a path inside the review's repository {root}; the file view shows only that repository's files"
        ));
    }
    Ok(join(&[root, path]))
}

fn answer(path: &str, hash: String, rows: Vec<ReviewRow>) -> ReviewFileResultMessage {
    ReviewFileResultMessage {
        success: true,
        path: Some(path.into()),
        hash: Some(hash),
        rows: Some(rows).filter(|rows| !rows.is_empty()),
        ..ReviewFileResultMessage::default()
    }
}

/// The bytes of the rows, when they are more than one frame carries.
fn too_large(answer: &ReviewFileResultMessage) -> Option<usize> {
    let size = json(&answer.rows).map_or(0, |rows| rows.len());
    (size > MAX_FILE_ROWS_BYTES).then_some(size)
}

/// A file of the repository with its change since base.
pub async fn file(
    ctx: &CancelCtx,
    client: &Client,
    text: &str,
    path: &str,
) -> Result<ReviewFileResultMessage, String> {
    let repo = Repository::open(ctx, client, text).await?;
    let full = local(&repo.root, path)?;
    let now = files::outside(move |fs| read_now(fs, &full)).await;
    let now = now.map_err(|err| format!("{path}: {err}"))?;
    let base = repo.base_text(ctx, client, path).await;
    let base = base.map_err(|err| format!("{path}: {err}"))?;
    if now.is_none() && base.is_none() {
        return Err(format!("{path} exists neither now nor at base"));
    }
    let head = repo.head_text(ctx, client, path).await;
    let (path, has_base) = (path.to_string(), repo.base.is_some());
    files::run(move |_| compare(&path, has_base, base, head, now)).await
}

fn compare(
    path: &str,
    has_base: bool,
    base: Option<TextFile>,
    head: Option<TextFile>,
    now: Option<TextFile>,
) -> Result<ReviewFileResultMessage, String> {
    let hash = now.as_ref().map(TextFile::hash).unwrap_or_default();
    let [base, head, now] = [&base, &head, &now].map(|text| text.as_ref().map(TextFile::lines));
    let now = now.unwrap_or_default();
    let (mut rows, complete) = match has_base {
        true => rows(base.as_deref().unwrap_or_default(), &now, 1, now.len()),
        false => (unchanged_rows(&now), true),
    };
    if let Some(head) = head.as_deref() {
        let head_to_now = LineMap::new(head, &now);
        with_heads(&mut rows, base.as_deref(), Some(head), Some(&head_to_now));
    }
    let mut answer = answer(path, hash, rows);
    if !complete {
        answer.problem = Some(format!(
            "{path} changed too much since base to diff line by line within {DIFF_BUDGET} search steps, so part of it shows as one replaced block."
        ));
    }
    match too_large(&answer) {
        Some(size) => Err(format!(
            "{path} with its change from base is {size} bytes as rows; the file view carries at most {MAX_FILE_ROWS_BYTES} bytes in one frame"
        )),
        None => Ok(answer),
    }
}

fn unchanged_rows(now: &[Line]) -> Vec<ReviewRow> {
    let lines = now.iter().enumerate();
    lines.map(|(at, line)| unchanged(at + 1, line)).collect()
}

/// A file that belongs to no repository, as it is now.
pub async fn outside_file(path: &str) -> Result<ReviewFileResultMessage, String> {
    let path = path.to_string();
    files::outside(move |fs| {
        let now = read_now(fs, &path).map_err(|err| format!("{path}: {err}"))?;
        let now = now.ok_or_else(|| format!("{path} does not exist"))?;
        let answer = answer(&path, now.hash(), unchanged_rows(&now.lines()));
        match too_large(&answer) {
            Some(size) => Err(format!("{path} is {size} bytes as rows; the file view carries at most {MAX_FILE_ROWS_BYTES} bytes in one frame")),
            None => Ok(answer),
        }
    })
    .await
}

/// The repository's files that the query names, and the lines that hold it.
pub async fn search(
    ctx: &CancelCtx,
    client: &Client,
    text: &str,
    query: &str,
) -> Result<ReviewSearchResultMessage, String> {
    let repo = Repository::open(ctx, client, text).await?;
    let query = query.trim();
    let mut answer = ReviewSearchResultMessage {
        success: true,
        ..ReviewSearchResultMessage::default()
    };
    if query.is_empty() {
        return Ok(answer);
    }
    let files = client.list_files(ctx, &repo.root).await;
    let (all, wanted) = (files.map_err(|err| err.to_string())?, query.to_string());
    let mut files = files::run(move |_| files_named(&all, &wanted)).await;
    let (per_file, hits, bytes) = (
        MAX_SEARCH_HITS_IN_FILE,
        MAX_SEARCH_HITS,
        MAX_SEARCH_HIT_BYTES,
    );
    let found = client.grep(ctx, &repo.root, query, per_file, hits, bytes);
    let found = found.await.map_err(|err| err.to_string())?;
    let mut limits = Vec::new();
    if files.len() > MAX_SEARCH_FILES {
        limits.push(format!(
            "{} files match by name; the first {MAX_SEARCH_FILES} are shown",
            files.len()
        ));
        files.truncate(MAX_SEARCH_FILES);
    }
    if found.more {
        limits.push(format!(
            "over {hits} lines match; the first {hits} are shown"
        ));
    }
    if !found.crowded.is_empty() {
        let crowded = found.crowded.iter().map(|path| tolerant_text(path));
        let crowded = crowded.collect::<Vec<_>>().join(", ");
        limits.push(format!(
            "{crowded} match on more than {per_file} lines; the first {per_file} of each are shown"
        ));
    }
    let hits = found.hits.into_iter().map(|hit| ReviewSearchHit {
        path: tolerant_text(&hit.path).into(),
        line: hit.line,
        text: tolerant_text(&hit.text).into(),
    });
    answer.hits = Some(hits.collect()).filter(|hits: &Vec<_>| !hits.is_empty());
    answer.files = Some(files).filter(|files| !files.is_empty());
    if !limits.is_empty() {
        answer.problem = Some(format!(
            "{}. Search for something more specific.",
            limits.join("; ")
        ));
    }
    Ok(answer)
}

/// Those whose own name holds the query, then those whose folder does.
fn files_named(files: &[BString], query: &str) -> Vec<String> {
    let query = to_lower(query);
    let (mut by_name, mut by_folder) = (Vec::new(), Vec::new());
    for path in files {
        let path = tolerant_text(path).into_owned();
        let lower = to_lower(&path);
        let name = lower.rfind('/').map_or(0, |slash| slash + 1);
        if lower[name..].contains(&query) {
            by_name.push(path);
        } else if lower.contains(&query) {
            by_folder.push(path);
        }
    }
    by_name.sort();
    by_folder.sort();
    by_name.append(&mut by_folder);
    by_name
}

/// Replaces lines of a file that is still what the writer read. Any other file is a conflict, and stays as it is.
pub fn edit(
    fs: &Fs,
    text: &str,
    edit: &ReviewEditMessage,
    store_for: impl FnOnce(&str) -> Store,
) -> Result<ReviewEditResultMessage, String> {
    let meta = frontmatter(text);
    let Some(root) = meta.absolute("repository") else {
        return Err(NO_REPOSITORY.into());
    };
    let path = &edit.path;
    let full = local(&root.value, path)?;
    if clean(path).split('/').any(|part| part == ".git") {
        return Err(format!(
            "{path} is inside .git; attn edits only the files of the working tree"
        ));
    }
    if let Ok(info) = fs.metadata(&full)
        && info.len() > MAX_FILE_SIZE
    {
        return Err(format!(
            "{path} is {} bytes; attn edits files up to {MAX_FILE_SIZE} bytes. Make this change in an editor",
            info.len()
        ));
    }
    let store = store_for(&root.value).with_dot_paths();
    let (current, hash) = store
        .read(fs, path)
        .map_err(|err| format!("{path}: {err}"))?;
    let conflict = |current| ReviewEditResultMessage {
        success: true,
        conflict: true,
        current_hash: Some(current),
        ..ReviewEditResultMessage::default()
    };
    if hash != edit.base_hash {
        return Ok(conflict(hash));
    }
    let current = TextFile(current);
    let lines = current.lines();
    let (from, to) = (edit.from, edit.to);
    if from < 1 || to < from || to > lines.len() as i64 {
        let length = lines.len();
        return Err(format!(
            "{path} has {length} lines; lines {from}–{to} are not in it"
        ));
    }
    let (before, after) = (&lines[..from as usize - 1], &lines[to as usize..]);
    let ending: &[u8] = match lines[from as usize - 1].ends_with(b"\r") {
        true => b"\r",
        false => b"",
    };
    let replacement = edit.text.split('\n');
    let replacement: Vec<Vec<u8>> = replacement
        .map(|line| [line.as_bytes(), ending].concat())
        .collect();
    let replaced = before.iter().copied();
    let replaced = replaced.chain(replacement.iter().map(|line| &line[..]));
    let replaced: Vec<Line> = replaced.chain(after.iter().copied()).collect();
    let mut written = replaced.join(&b'\n');
    if current.0.ends_with(b"\n") {
        written.push(b'\n');
    }
    if written.len() as u64 > MAX_FILE_SIZE {
        return Err(format!(
            "{path} would be {} bytes after the edit; attn edits files up to {MAX_FILE_SIZE} bytes. Make this change in an editor",
            written.len()
        ));
    }
    let wrote = store.write(fs, path, &written, &edit.base_hash);
    match wrote.map_err(|err| format!("{path}: {err}"))? {
        Written::Conflict { current_hash } => Ok(conflict(current_hash)),
        Written::Hash(hash) => Ok(ReviewEditResultMessage {
            success: true,
            hash: Some(hash),
            ..ReviewEditResultMessage::default()
        }),
    }
}
