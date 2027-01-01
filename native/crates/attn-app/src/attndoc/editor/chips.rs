use std::collections::BTreeMap;
use std::ops::Range;
use std::sync::Arc;

use attn_protocol::{CrewMember, Seed, Session};

use crate::attndoc::Block;
use crate::markdown::diagram_comments::DiagramComments;
use crate::references::{self, Subject};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ResolvedChip {
    pub(crate) kind: String,
    pub(crate) target: String,
    pub(crate) label: String,
    pub(crate) resolved: bool,
}

impl ResolvedChip {
    pub(crate) fn names(&self) -> Option<Subject> {
        match self.kind.as_str() {
            "seed" => Some(Subject::Seed(self.target.clone())),
            "session" => Some(Subject::Session(self.target.clone())),
            "link" => references::subject(&self.target),
            _ => None,
        }
    }
}

pub(crate) struct ChipLookup<'a> {
    pub(crate) profile_id: &'a str,
    pub(crate) seeds: &'a [Arc<Seed>],
    pub(crate) sessions: &'a [Session],
    pub(crate) crew: &'a [CrewMember],
    pub(crate) notebook_paths: &'a [String],
    pub(crate) commented: Option<&'a CommentedDiagrams>,
}

/// The diagrams of a document that takes comments, by block, with where its Markdown writes them.
#[derive(Hash)]
pub(crate) struct CommentedDiagrams {
    pub(crate) comments: DiagramComments,
    pub(crate) written: BTreeMap<String, Range<usize>>,
}

pub(crate) fn chips_in_block(block: &Block, lookup: &ChipLookup<'_>) -> Vec<ResolvedChip> {
    let mut out = Vec::new();
    for run in &block.c {
        for mark in &run.marks {
            if !matches!(
                mark.tag.as_str(),
                "seed" | "doc" | "session" | "pr" | "crew" | "link"
            ) {
                continue;
            }
            let target = mark
                .args
                .first()
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_owned();
            let fallback = if run.text.trim().is_empty() {
                target.clone()
            } else {
                run.text.clone()
            };
            out.push(resolve_chip(
                &mark.tag,
                &target,
                mark.args.get(1).and_then(|v| v.as_str()),
                fallback,
                lookup,
            ));
        }
    }
    out
}

fn resolve_chip(
    kind: &str,
    target: &str,
    owner_profile: Option<&str>,
    fallback: String,
    lookup: &ChipLookup<'_>,
) -> ResolvedChip {
    if let Some(owner) = owner_profile
        && !owner.is_empty()
        && owner != lookup.profile_id
    {
        return ResolvedChip {
            kind: kind.to_owned(),
            target: target.to_owned(),
            label: fallback,
            resolved: false,
        };
    }
    match kind {
        "seed" => {
            if let Some(seed) = lookup
                .seeds
                .iter()
                .find(|s| s.id.as_str() == target && s.profile_id.as_str() == lookup.profile_id)
            {
                let label = if seed.title.trim().is_empty() {
                    seed.id.clone()
                } else {
                    format!("{} · {}", seed.id, seed.title.trim())
                };
                return ResolvedChip {
                    kind: "seed".to_owned(),
                    target: seed.id.clone(),
                    label,
                    resolved: true,
                };
            }
            ResolvedChip {
                kind: "seed".to_owned(),
                target: target.to_owned(),
                label: fallback,
                resolved: false,
            }
        }
        "doc" => {
            let clean = target.trim_start_matches('/');
            let found = !clean.is_empty()
                && !target.starts_with('/')
                && lookup
                    .notebook_paths
                    .iter()
                    .any(|p| p.trim_start_matches('/') == clean);
            if found {
                let title = clean
                    .rsplit('/')
                    .next()
                    .unwrap_or(clean)
                    .trim_end_matches(".attndoc")
                    .trim_end_matches(".md");
                return ResolvedChip {
                    kind: "doc".to_owned(),
                    target: clean.to_owned(),
                    label: title.to_owned(),
                    resolved: true,
                };
            }
            ResolvedChip {
                kind: "doc".to_owned(),
                target: target.to_owned(),
                label: fallback,
                resolved: false,
            }
        }
        "session" => {
            if let Some(sess) = lookup
                .sessions
                .iter()
                .find(|s| s.id.as_str() == target && s.profile_id.as_str() == lookup.profile_id)
            {
                let label = sess
                    .title
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or(sess.label.as_str())
                    .to_owned();
                return ResolvedChip {
                    kind: "session".to_owned(),
                    target: sess.id.as_str().to_owned(),
                    label,
                    resolved: true,
                };
            }
            ResolvedChip {
                kind: "session".to_owned(),
                target: target.to_owned(),
                label: fallback,
                resolved: false,
            }
        }
        "crew" => {
            if let Some(member) = lookup.crew.iter().find(|m| {
                (m.id == target || m.name.eq_ignore_ascii_case(target))
                    && m.profile_id.as_str() == lookup.profile_id
            }) {
                return ResolvedChip {
                    kind: "crew".to_owned(),
                    target: member.id.clone(),
                    label: member.name.clone(),
                    resolved: true,
                };
            }
            ResolvedChip {
                kind: "crew".to_owned(),
                target: target.to_owned(),
                label: fallback,
                resolved: false,
            }
        }
        "pr" => ResolvedChip {
            kind: "pr".to_owned(),
            target: target.to_owned(),
            label: fallback,
            resolved: target.starts_with("https://") || target.starts_with("http://"),
        },
        "link" => ResolvedChip {
            kind: "link".to_owned(),
            target: target.to_owned(),
            label: fallback,
            resolved: !target.trim().is_empty(),
        },
        _ => ResolvedChip {
            kind: kind.to_owned(),
            target: target.to_owned(),
            label: fallback,
            resolved: false,
        },
    }
}
