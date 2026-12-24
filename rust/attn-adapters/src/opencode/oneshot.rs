use std::collections::BTreeMap;
use std::time::Duration;

use attn_harness::harness::{OneShot, OneShotFailure, OneShotRequest, OneShotResult, OneShotUsage};
use attn_harness::{Error, RawJson, headless};
use attn_rt::files;
use attn_rt::gojson::{self, from_json};
use attn_rt::golang::filepath::{clean, join, mkdir_all};
use attn_rt::{CancelCtx, random};
use futures_util::future::BoxFuture;
use serde::de::IgnoredAny;

use super::api::{CreateSession, Endpoint, Generated, Location, ModelRef, everything};
use super::doing;
use super::harness::{MACHINE_SCOPE, OpenCode, pinned_model};
use super::server::Held;
use super::view::first_value;

/// callCleanupLimit in Go: a tripwire on deleting a model call's conversation, as a live 2.5.1 server deleted one in 10 ms.
const CLEANUP_LIMIT: Duration = Duration::from_secs(5);

const CALL_PREFIX: &str = "ses_attncall";

impl OneShot for OpenCode {
    fn run<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        req: OneShotRequest,
    ) -> BoxFuture<'a, Result<OneShotResult, OneShotFailure>> {
        Box::pin(self.ask(ctx, req))
    }
}

impl OpenCode {
    async fn ask(
        &self,
        ctx: &CancelCtx,
        req: OneShotRequest,
    ) -> Result<OneShotResult, OneShotFailure> {
        let model = pinned_model(&req.model, &req.effort)?;
        let profile = match &req.profile[..] {
            "" => MACHINE_SCOPE,
            profile => profile,
        };
        let Held { at, lease } = self.0.ensure_held(ctx, profile).await?;
        let answered = match self.folder(profile, &req.dir).await {
            Ok(dir) => answer(ctx, &at, model, dir, &req).await,
            Err(err) => Err(err.into()),
        };
        drop(lease);
        answered
    }

    /// Where the call runs: a folder of attn's own when it names none.
    async fn folder(&self, profile: &str, named: &str) -> Result<String, Error> {
        if !named.is_empty() {
            return Ok(clean(named));
        }
        let dir = join(&[&self.0.profile_dir(profile), "calls"]);
        let made = files::run(move |fs| {
            mkdir_all(fs, &dir, 0o700)?;
            Ok::<_, Error>(dir)
        });
        let made = made.await;
        made.map_err(doing("create the folder model calls run in"))
    }
}

async fn answer(
    ctx: &CancelCtx,
    at: &Endpoint,
    model: Option<ModelRef>,
    dir: String,
    req: &OneShotRequest,
) -> Result<OneShotResult, OneShotFailure> {
    let id = CALL_PREFIX.to_string() + &random::hex(9);
    let answered = generate(ctx, at, model, dir, req, &id).await;
    let (cleanup, _limit) = ctx.without_cancel().with_timeout(CLEANUP_LIMIT);
    let _ = at.delete_session(&cleanup, &id).await;
    answered
}

async fn generate(
    ctx: &CancelCtx,
    at: &Endpoint,
    model: Option<ModelRef>,
    dir: String,
    req: &OneShotRequest,
    id: &str,
) -> Result<OneShotResult, OneShotFailure> {
    let asked = CreateSession {
        id: id.into(),
        location: Location { directory: dir },
        model,
        metadata: BTreeMap::from([("attn", "model call".into())]),
        permissions: everything("deny"),
    };
    let created = at.create_session(ctx, &asked).await;
    let created = created.map_err(doing("open the call's OpenCode conversation"))?;
    let archived = at.archive(ctx, &created.id).await;
    archived.map_err(doing("archive the call's OpenCode conversation"))?;
    let out = match at.generate(ctx, &created.id, &prompt(req)).await {
        Ok(out) => out,
        Err(err) => {
            if let Some(ended) = ctx.err() {
                return Err(Error::from(ended).into());
            }
            let said = err.to_string();
            return Err(OneShotFailure {
                error: headless::classify_failure(&said).into(),
                result: Box::new(OneShotResult {
                    failure_output: said,
                    ..OneShotResult::default()
                }),
            });
        }
    };
    let text = out.text.trim().to_string();
    let schema = req.schema.text().trim();
    let structured = match schema {
        "" => None,
        schema => extract_structured_json(&text, schema),
    };
    let model = created.model;
    Ok(OneShotResult {
        model: model.map_or(String::new(), |m| format!("{}/{}", m.provider, m.id)),
        structured: RawJson::new(structured.unwrap_or_default()),
        usage: usage_of(&out),
        text,
        ..OneShotResult::default()
    })
}

fn usage_of(out: &Generated) -> OneShotUsage {
    let (tokens, cache) = (&out.tokens, &out.tokens.cache);
    OneShotUsage {
        tokens_in: tokens
            .input
            .wrapping_add(cache.read)
            .wrapping_add(cache.write),
        tokens_out: tokens.output.wrapping_add(tokens.reasoning),
        cache_read: cache.read,
        cache_write: cache.write,
        cost_usd: out.cost,
        turns: 1,
        ..OneShotUsage::default()
    }
}

pub(super) fn prompt(req: &OneShotRequest) -> String {
    let mut parts = Vec::new();
    let (system, schema) = (req.system.trim(), req.schema.text().trim());
    if !system.is_empty() {
        parts.push(system.to_string());
    }
    if !schema.is_empty() {
        parts.push(format!("Respond with a single JSON value matching this JSON Schema and nothing else (no markdown fences, no commentary):\n{schema}"));
    }
    parts.push(req.input.clone());
    parts.join("\n\n")
}

from_json! {
    struct Schema {
        #[serde(rename = "type")]
        root: String,
    }
}

/// The JSON of the schema's type in an answer: all of it, one fenced block, or the first value in its words.
pub(super) fn extract_structured_json<'a>(text: &'a str, schema: &str) -> Option<&'a str> {
    let schema: Schema = gojson::read(schema.as_bytes()).unwrap_or_default();
    let (want, text) = (&schema.root[..], text.trim());
    if is_json_of(text, want) {
        return Some(text);
    }
    let mut rest = text;
    while let Some((_, opened)) = rest.split_once("```")
        && let Some((_, body)) = opened.split_once('\n')
        && let Some((block, after)) = body.split_once("```")
    {
        if is_json_of(block.trim(), want) {
            return Some(block.trim());
        }
        rest = after;
    }
    let starts = |byte: u8| match want {
        "object" => byte == b'{',
        "array" => byte == b'[',
        "" => matches!(byte, b'{' | b'['),
        _ => true,
    };
    let bytes = text.bytes().enumerate();
    let mut starting = bytes.filter(|(_, byte)| starts(*byte));
    starting.find_map(|(at, _)| {
        let value = first_value(text.get(at..)?).ok()?;
        is_json_of(value, want).then_some(value)
    })
}

fn is_json_of(text: &str, want: &str) -> bool {
    let opens = match want {
        "object" => text.starts_with('{'),
        "array" => text.starts_with('['),
        _ => true,
    };
    opens && gojson::read::<IgnoredAny>(text.as_bytes()).is_some()
}

/// Deletes the conversations of model calls that a daemon left behind when it stopped.
pub(super) async fn sweep_calls(ctx: &CancelCtx, at: &Endpoint) -> Result<(), Error> {
    for conversation in at.sessions(ctx, "archived", "true").await? {
        if conversation.id.starts_with(CALL_PREFIX) {
            at.delete_session(ctx, &conversation.id).await?;
        }
    }
    Ok(())
}
