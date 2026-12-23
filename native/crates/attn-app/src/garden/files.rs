use std::collections::HashSet;

use attn_protocol::{
    SeedCheckEvidence, SeedDocument, SeedFile, SeedFileTargetMessage, SeedFileTargetResultMessage,
    SeedFileTransferMessage, SeedLinkedDocument, SeedNoteMessage,
};
use attn_ui::blocks::{Block, Inline, Refusal, Stack};
use attn_ui::system::{Link, Type, words};
use rune::{El, FileDialogOptions, Tx};

use super::sheet::{Sheet, said};
use super::spot::Spot;
use super::view::quiet;
use crate::State;
use crate::file_openers::Openers;
use crate::markdown::links::{SeedFileOpens, open_seed_path, opens_here};
use crate::requests::Refused;

struct Presented {
    kind: String,
    primary: String,
    secondary: String,
    path: String,
    href: String,
}

fn present(reference: &SeedLinkedDocument) -> Presented {
    let path = reference.path.clone().unwrap_or_default();
    let (dir, name) = path.rsplit_once('/').unwrap_or(("", &path));
    let blank = Presented {
        kind: "link".into(),
        primary: String::new(),
        secondary: String::new(),
        path: String::new(),
        href: String::new(),
    };
    match reference.kind.as_str() {
        "markdown_file" | "repository" => {
            let secondary = [reference.repository.as_deref().unwrap_or(""), dir]
                .into_iter()
                .filter(|p| !p.is_empty())
                .collect::<Vec<_>>()
                .join(" / ");
            Presented {
                kind: if reference.kind == "repository" {
                    "repo file"
                } else {
                    "linked file"
                }
                .into(),
                primary: if name.is_empty() { &path } else { name }.to_owned(),
                secondary,
                path: path.clone(),
                ..blank
            }
        }
        "notebook" => Presented {
            kind: "notebook".into(),
            primary: reference.notebook_document_id.clone().unwrap_or_default(),
            ..blank
        },
        _ => match reference.url.as_deref().filter(|u| !u.is_empty()) {
            Some(url) => match pull_request(url) {
                Some((sort, number, repo)) => Presented {
                    kind: sort.into(),
                    primary: format!("#{number}"),
                    secondary: repo,
                    href: url.to_owned(),
                    ..blank
                },
                None => {
                    let rest = url.split_once("://").map_or(url, |(_, r)| r);
                    let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
                    let path = path.split('#').next().unwrap_or("").trim_end_matches('/');
                    Presented {
                        kind: "link".into(),
                        primary: host.trim_start_matches("www.").to_owned(),
                        secondary: if path.is_empty() {
                            String::new()
                        } else {
                            format!("/{path}")
                        },
                        href: url.to_owned(),
                        ..blank
                    }
                }
            },
            None => Presented {
                kind: reference.kind.clone(),
                primary: reference
                    .repository
                    .clone()
                    .unwrap_or_else(|| reference.kind.clone()),
                ..blank
            },
        },
    }
}

fn pull_request(url: &str) -> Option<(&'static str, String, String)> {
    let rest = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))?;
    let rest = rest.strip_prefix("www.").unwrap_or(rest);
    let mut parts = rest.strip_prefix("github.com/")?.split('/');
    let (owner, repo, sort, number) = (parts.next()?, parts.next()?, parts.next()?, parts.next()?);
    let number: String = number.chars().take_while(char::is_ascii_digit).collect();
    let sort = match sort {
        "pull" => "pull request",
        "issues" => "issue",
        _ => return None,
    };
    (!owner.is_empty() && !repo.is_empty() && !number.is_empty())
        .then(|| (sort, number, format!("{owner}/{repo}")))
}

fn bytes(size: i64) -> String {
    let digits = size.to_string();
    let mut grouped = String::new();
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            grouped.push(',');
        }
        grouped.push(digit);
    }
    format!("{grouped} bytes")
}

impl Sheet<'_> {
    pub(super) fn files(&self, document: Option<&SeedDocument>) -> Option<Block> {
        let document = document?;
        if document.files.is_empty() && document.references.is_empty() {
            return None;
        }
        let id = &document.seed.id;
        let missing = super::missing(self.garden, id);
        let mut list = Stack::tight().role("list").w_full();
        for file in &document.files {
            list = list.child(self.kept(id, file));
        }
        for (n, reference) in document.references.iter().enumerate() {
            list = list.child(self.linked(id, n, reference, missing));
        }
        Some(
            self.section("files", "Files")
                .push(Block::custom(self.key("files.list"), list))
                .build(self.t),
        )
    }

    fn kept(&self, id: &str, file: &SeedFile) -> El {
        let t = self.t;
        let spot = Spot::new(&self.prefix, id, &format!("file.{}", file.filename));
        let shown = self.garden.shown(&spot);
        let mut actions = Inline::tight();
        let target = file.relative_target.clone();
        if opens_here(&file.filename, &self.readings.openers) {
            let how = SeedFileOpens::of(&file.filename, &self.readings.openers);
            let (opened, target) = (spot.clone(), target.clone());
            let label = if how == SeedFileOpens::DefaultApp {
                IN_DEFAULT_APP
            } else {
                "Open"
            };
            actions = actions.child(
                quiet(label)
                    .disabled(shown.busy)
                    .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                        open_kept(&opened, state, &target, Show::Open(how), tx)
                    })
                    .build(t)
                    .key(spot.key("open"))
                    .into(),
            );
        }
        let revealed = spot.clone();
        actions = actions.child(
            quiet("Reveal")
                .disabled(shown.busy)
                .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                    open_kept(&revealed, state, &target, Show::Reveal, tx)
                })
                .build(t)
                .key(spot.key("reveal"))
                .into(),
        );
        let (moved, filename) = (spot.clone(), file.filename.clone());
        actions = actions.child(
            quiet("Move out")
                .disabled(shown.busy)
                .on_press_tx(move |_: &mut State, tx: &mut Tx| move_out(&moved, &filename, tx))
                .build(t)
                .key(spot.key("move-out"))
                .into(),
        );
        let line = Inline::loose()
            .w_full()
            .child(said("file", t))
            .child(words(file.filename.clone(), Type::Body, t.text_primary))
            .child(said(bytes(file.size), t))
            .child(actions);
        let named = format!("{} · {}", file.filename, bytes(file.size));
        self.file_row(&spot, &named, line, shown.failure)
    }

    fn linked(
        &self,
        id: &str,
        n: usize,
        reference: &SeedLinkedDocument,
        missing: Option<&HashSet<String>>,
    ) -> El {
        let t = self.t;
        let spot = Spot::new(&self.prefix, id, &format!("reference.{n}"));
        let shown = self.garden.shown(&spot);
        let shown_as = present(reference);
        let gone = !shown_as.path.is_empty() && missing.is_some_and(|m| m.contains(&shown_as.path));
        let mut line = Inline::loose()
            .w_full()
            .child(said(shown_as.kind.clone(), t));
        let primary = if !shown_as.href.is_empty() {
            let href = shown_as.href.clone();
            El::from(
                Link::new(spot.key("open"), shown_as.primary.clone())
                    .kind(Type::Body)
                    .ink(t.text_primary)
                    .build(t),
            )
            .help(href.clone())
            .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                if let Err(why) = tx.open_url(&href) {
                    state
                        .window
                        .notify(format!("Could not open {href}: {why}"), tx);
                }
            })
            .role("link")
        } else if !shown_as.path.is_empty() && !gone {
            let path = shown_as.path.clone();
            El::from(
                Link::new(spot.key("open"), shown_as.primary.clone())
                    .kind(Type::Body)
                    .ink(t.text_primary)
                    .build(t),
            )
            .help(path.clone())
            .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                crate::file_openers::open(state, path.clone(), None, None, tx)
            })
        } else {
            words(shown_as.primary.clone(), Type::Body, t.text_primary)
        };
        line = line.child(primary);
        if !shown_as.secondary.is_empty() {
            line = line.child(said(shown_as.secondary.clone(), t));
        }
        if gone {
            line = line.child(words("not on disk", Type::Small, t.error).key(spot.key("gone")));
        }
        if !shown_as.href.is_empty() {
            line = line.child(said("↗", t).label("opens outside attn"));
        }
        if reference.kind == "markdown_file" {
            let mut actions = Inline::tight();
            for (label, part, operation) in [
                ("Move into seed", "move-in", "move"),
                ("Copy into seed", "copy-in", "copy"),
            ] {
                let (brought, reference) = (spot.clone(), reference.clone());
                actions = actions.child(
                    quiet(label)
                        .disabled(shown.busy)
                        .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                            bring_in(&brought, state, &reference, operation, tx)
                        })
                        .build(t)
                        .key(spot.key(part))
                        .into(),
                );
            }
            let (removed, reference) = (spot.clone(), reference.clone());
            actions = actions.child(
                quiet("Remove link")
                    .disabled(shown.busy)
                    .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                        remove_link(&removed, state, &reference, tx)
                    })
                    .build(t)
                    .key(spot.key("remove"))
                    .into(),
            );
            line = line.child(actions);
        }
        let mut named = format!("{} {}", shown_as.kind, shown_as.primary);
        if !shown_as.secondary.is_empty() {
            named.push_str(&format!(" · {}", shown_as.secondary));
        }
        if gone {
            named.push_str(" · not on disk");
        }
        self.file_row(&spot, &named, line, shown.failure)
    }

    fn file_row(&self, spot: &Spot, name: &str, line: El, failure: Option<&str>) -> El {
        let mut item = Stack::tight()
            .key(spot.key("row"))
            .role("listitem")
            .label(name.to_owned())
            .w_full()
            .child(line);
        if let Some(failure) = failure {
            item = item.child(Refusal::new(spot.key("error"), failure.to_owned()).build(self.t));
        }
        item
    }
}

const IN_DEFAULT_APP: &str = "Open in default app";

#[derive(Clone, Copy)]
pub(super) enum Show {
    Open(SeedFileOpens),
    Reveal,
}

impl Show {
    fn host(self, state: &State) -> Option<String> {
        match self {
            Show::Open(how) => how.host(state),
            Show::Reveal => crate::machine::Machines::of(&state.facts).app_host(),
        }
    }
}

fn open_kept(spot: &Spot, state: &mut State, target: &str, how: Show, tx: &mut Tx) {
    let (seed_id, relative_target) = (spot.seed().to_owned(), target.to_owned());
    let host = how.host(state);
    let at = host.clone();
    let home = spot.key(match how {
        Show::Open(_) => "open",
        Show::Reveal => "reveal",
    });
    spot.send_as(
        state,
        None,
        |request_id| target_of(seed_id, relative_target, host, request_id),
        home,
        move |state, answer, tx| {
            let path = answer
                .parse::<SeedFileTargetResultMessage>()
                .filter(|r| r.success)
                .and_then(|r| r.result)
                .and_then(|r| r.path);
            if let Some(path) = path {
                show(state, &path, at.as_deref(), how, tx);
            }
        },
        tx,
    );
}

pub(super) enum Opens {
    Kept { target: String, how: Show },
    Page(String),
    Markdown(String),
}

impl Opens {
    pub(super) fn help(&self) -> Option<&'static str> {
        let Opens::Kept { how, .. } = self else {
            return None;
        };
        match how {
            Show::Open(SeedFileOpens::DefaultApp) => Some(IN_DEFAULT_APP),
            _ => None,
        }
    }
}

pub(super) fn opens(
    evidence: &SeedCheckEvidence,
    document: Option<&SeedDocument>,
    openers: &Openers,
) -> Option<Opens> {
    if let Some(url) = &evidence.url {
        return Some(Opens::Page(url.clone()));
    }
    let named = evidence.file.as_deref()?;
    let document = document?;
    if let Some(kept) = document.files.iter().find(|a| a.filename == named) {
        let how = if opens_here(&kept.filename, openers) {
            Show::Open(SeedFileOpens::of(&kept.filename, openers))
        } else {
            Show::Reveal
        };
        return Some(Opens::Kept {
            target: kept.relative_target.clone(),
            how,
        });
    }
    let reference = document.references.iter().find(|r| label_of(r) == named)?;
    match (&reference.url, reference.kind.as_str(), &reference.path) {
        (Some(url), _, _) => Some(Opens::Page(url.clone())),
        (None, "markdown_file", Some(path)) => Some(Opens::Markdown(path.clone())),
        _ => None,
    }
}

fn label_of(reference: &SeedLinkedDocument) -> &str {
    [
        &reference.path,
        &reference.notebook_document_id,
        &reference.url,
        &reference.repository,
    ]
    .into_iter()
    .flatten()
    .map(String::as_str)
    .find(|s| !s.is_empty())
    .unwrap_or(&reference.kind)
}

pub(super) fn open_evidence(state: &mut State, seed: &str, opens: &Opens, tx: &mut Tx) {
    match opens {
        Opens::Kept { target, how } => {
            let (seed_id, relative_target, how) = (seed.to_owned(), target.clone(), *how);
            let host = how.host(state);
            let at = host.clone();
            state.act(
                |request_id| target_of(seed_id, relative_target, host, request_id),
                Refused::Prefixed("Could not open the evidence"),
                move |state, reply, tx| {
                    let path = reply
                        .parse::<SeedFileTargetResultMessage>()
                        .and_then(|r| r.result)
                        .and_then(|r| r.path);
                    if let Some(path) = path {
                        show(state, &path, at.as_deref(), how, tx);
                    }
                },
                tx,
            );
        }
        Opens::Page(url) => {
            if let Err(why) = tx.open_url(url) {
                state
                    .window
                    .notify(format!("Could not open {url}: {why}"), tx);
            }
        }
        Opens::Markdown(path) => crate::file_openers::open(state, path.clone(), None, None, tx),
    }
}

fn target_of(
    seed_id: String,
    relative_target: String,
    host: Option<String>,
    request_id: String,
) -> SeedFileTargetMessage {
    SeedFileTargetMessage {
        seed_id,
        relative_target,
        purpose: "file".into(),
        host,
        request_id,
        ..SeedFileTargetMessage::new()
    }
}

fn show(state: &mut State, path: &str, host: Option<&str>, how: Show, tx: &mut Tx) {
    let shown = match how {
        Show::Open(how) => open_seed_path(state, how, path.to_owned(), host, None, tx),
        Show::Reveal => match crate::machine::Machines::of(&state.facts).refuse_open(path, host) {
            Some(refusal) => Err(refusal),
            None => tx.reveal_path(path).map_err(|why| format!("{path}: {why}")),
        },
    };
    if let Err(why) = shown {
        state
            .window
            .notify(format!("Could not show the seed's file: {why}"), tx);
    }
}

fn move_out(spot: &Spot, filename: &str, tx: &mut Tx) {
    let options = FileDialogOptions {
        title: "Move file out of this seed".into(),
        file_name: Some(filename.to_owned()),
        ..FileDialogOptions::default()
    };
    let (spot, filename) = (spot.clone(), filename.to_owned());
    tx.save_file(options, move |state: &mut State, chosen, tx| {
        let destination = match chosen {
            Ok(Some(destination)) => destination,
            Ok(None) => return,
            Err(why) => {
                return state
                    .window
                    .notify(format!("Could not ask where to move {filename}: {why}"), tx);
            }
        };
        let seed_id = spot.seed().to_owned();
        let host = crate::machine::Machines::of(&state.facts).app_host();
        spot.send(
            state,
            |request_id| SeedFileTransferMessage {
                seed_id,
                operation: "detach".into(),
                filename: Some(filename),
                destination_path: Some(destination.to_string_lossy().into_owned()),
                host,
                request_id: Some(request_id),
                ..SeedFileTransferMessage::new()
            },
            spot.key("move-out"),
            tx,
        );
    });
}

fn bring_in(
    spot: &Spot,
    state: &mut State,
    reference: &SeedLinkedDocument,
    operation: &'static str,
    tx: &mut Tx,
) {
    let path = reference.path.clone().unwrap_or_default();
    if path.starts_with('/') {
        return transfer(spot, state, reference.clone(), operation, (path, None), tx);
    }
    let options = FileDialogOptions {
        title: "Choose the linked file to bring into this seed".into(),
        ..FileDialogOptions::default()
    };
    let (spot, reference) = (spot.clone(), reference.clone());
    tx.open_file(options, move |state: &mut State, chosen, tx| match chosen {
        Ok(Some(source)) => {
            let source = source.to_string_lossy().into_owned();
            let here = crate::machine::Machines::of(&state.facts).app_host();
            transfer(&spot, state, reference, operation, (source, here), tx)
        }
        Ok(None) => {}
        Err(why) => state
            .window
            .notify(format!("Could not ask for the linked file: {why}"), tx),
    });
}

fn transfer(
    spot: &Spot,
    state: &mut State,
    reference: SeedLinkedDocument,
    operation: &str,
    (source, host): (String, Option<String>),
    tx: &mut Tx,
) {
    let seed_id = spot.seed().to_owned();
    let operation = operation.to_owned();
    let home = spot.key(if operation == "move" {
        "move-in"
    } else {
        "copy-in"
    });
    spot.send(
        state,
        |request_id| SeedFileTransferMessage {
            seed_id,
            operation,
            source_path: Some(source),
            legacy_reference: Some(reference),
            host,
            request_id: Some(request_id),
            ..SeedFileTransferMessage::new()
        },
        home,
        tx,
    );
}

fn remove_link(spot: &Spot, state: &mut State, reference: &SeedLinkedDocument, tx: &mut Tx) {
    let (seed_id, document) = (spot.seed().to_owned(), reference.clone());
    spot.send(
        state,
        |request_id| SeedNoteMessage {
            seed_id,
            body: String::new(),
            kind: Some("detach".into()),
            document: Some(document),
            request_id: Some(request_id),
            ..SeedNoteMessage::new()
        },
        spot.key("remove"),
        tx,
    );
}
