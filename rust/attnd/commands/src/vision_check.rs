//! `attnd vision-check`: asks Claude a question about a picture.

use std::io::Read;
use std::sync::Arc;
use std::time::Duration;

use attn::go::flag::{Flag, FlagDefault, FlagSet};
use attn_adapters::claude;
use attn_claude_sdk::claudesdk::query::{Params, Prompt, Query};
use attn_claude_sdk::claudesdk::{
    Float, Options, ResultMessage, ToolsOption, UserMessage, query, to_raw,
};
use attn_foundation::{config, launchenv, modeltiers};
use attn_rt::files::{Fs, Outside};
use attn_rt::golang::text::{PathError, to_lower};
use attn_rt::golang::{filepath, quote};
use attn_rt::{CancelCtx, Lifetime, gojson, golang};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use parking_lot::Mutex;
use serde::Serialize;
use serde_json::json;

use crate::analytics::{OnFlagError, exit, parse_flags};
use attnd_base::commands::{block_on, disk};
use attnd_base::{errprintln, outprintln};

pub const USAGE: &str =
    "usage: attn vision-check <image> <question> [--model <id>] [--timeout 120s] [--json]";

const MAX_BASE64_BYTES: usize = 4_500_000;

const TITLE: &str = "attn vision-check";

const DEFAULT_TIMEOUT: Duration = Duration::from_secs(120);

#[derive(Serialize)]
pub struct Answer<'a> {
    answer: &'a str,
    model: &'a str,
    #[serde(serialize_with = "gojson::write_float")]
    cost_usd: f64,
    num_turns: i64,
    is_error: bool,
}

struct Asked {
    image: String,
    question: String,
    model: String,
    timeout: Duration,
    json: bool,
}

pub fn run(args: &[String]) {
    let asked = parse_args(args).unwrap_or_else(|err| {
        errprintln!("vision-check: {err}");
        exit(2);
    });
    let (message, claude) = prepare(&asked).unwrap_or_else(|err| {
        errprintln!("vision-check: {err}");
        exit(1);
    });
    let ended = block_on(ask_claude(&asked, claude, message));
    let Some(result) = ended.result else {
        let why = ended
            .error
            .unwrap_or_else(|| "claude ended without a result".into());
        errprintln!("vision-check: claude CLI failed: {why}\n{}", ended.stderr);
        exit(1);
    };
    if result.is_error || result.subtype != "success" {
        errprintln!("{}", result.result);
        exit(1);
    }
    let (model, cost, turns) = (&ended.model, result.total_cost_usd.0, result.num_turns);
    if !asked.json {
        outprintln!("{}", result.result);
        errprintln!("vision-check: model={model} cost_usd={cost:.4} turns={turns}");
        return;
    }
    let answer = Answer {
        answer: &result.result,
        model,
        cost_usd: cost,
        num_turns: turns,
        is_error: result.is_error,
    };
    match golang::json(&answer) {
        Ok(json) => outprintln!("{json}"),
        Err(err) => {
            errprintln!("vision-check: encode json: {err}");
            exit(1);
        }
    }
}

fn parse_args(args: &[String]) -> Result<Asked, String> {
    let flag = |name, default, usage| Flag {
        name,
        default,
        usage,
    };
    let timeout = FlagDefault::Duration(DEFAULT_TIMEOUT.as_nanos() as i64);
    let mut flags = FlagSet::new(
        "vision-check",
        &[
            flag(
                "model",
                FlagDefault::String(""),
                "model to use for the vision check; without it, the first standard model that Claude Code lists",
            ),
            flag("timeout", timeout, "timeout for the claude CLI call"),
            flag(
                "json",
                FlagDefault::Bool(false),
                "print a single compact JSON line instead of the bare answer",
            ),
        ],
    );
    let words = parse_interspersed(&mut flags, args)?;
    let (image, question) = match &words[..] {
        [image, question] => (image.clone(), question.clone()),
        [_, _, extra @ ..] => {
            return Err(format!("unexpected extra arguments: [{}]", extra.join(" ")));
        }
        _ => return Err(USAGE.into()),
    };
    Ok(Asked {
        image,
        question,
        model: flags.string("model").into(),
        timeout: Duration::from_nanos(u64::try_from(flags.duration("timeout")).unwrap_or(0)),
        json: flags.bool("json"),
    })
}

/// The words that are no flags, which may stand before and between the flags.
fn parse_interspersed(flags: &mut FlagSet<'_>, args: &[String]) -> Result<Vec<String>, String> {
    let mut words = Vec::new();
    let mut rest = args.to_vec();
    loop {
        parse_flags(flags, &rest, OnFlagError::Return).map_err(|err| err.to_string())?;
        let Some((word, after)) = flags.args().split_first() else {
            return Ok(words);
        };
        words.push(word.clone());
        rest = after.to_vec();
    }
}

fn prepare(asked: &Asked) -> Result<(UserMessage, String), String> {
    let media_type = media_type(&asked.image)?;
    let image = disk(|fs| read_file(fs, &asked.image))
        .map_err(|err| format!("read {}: {err}", asked.image))?;
    let encoded = STANDARD.encode(image);
    if encoded.len() > MAX_BASE64_BYTES {
        return Err(format!(
            "encoded image is {} bytes, over the {MAX_BASE64_BYTES} limit; capture with --crop/--max-dim first",
            encoded.len()
        ));
    }
    let message = message(&asked.question, media_type, &encoded);
    let claude = disk(find_claude)
        .ok_or("claude CLI not found on PATH, ~/.npm-global/bin, or ~/.local/bin")?;
    Ok((message, claude))
}

fn media_type(path: &str) -> Result<&'static str, String> {
    let extension = filepath::ext(path);
    match to_lower(extension).as_str() {
        ".png" => Ok("image/png"),
        ".jpg" | ".jpeg" => Ok("image/jpeg"),
        ".gif" => Ok("image/gif"),
        ".webp" => Ok("image/webp"),
        _ => Err(format!(
            "unsupported image extension {} (supported: .png, .jpg, .jpeg, .gif, .webp)",
            quote(extension)
        )),
    }
}

fn read_file(fs: &Fs, path: &str) -> Result<Vec<u8>, PathError> {
    let opened = fs.open(std::fs::OpenOptions::new().read(true), path);
    let mut file = opened.map_err(|err| PathError::new("open", path, err))?;
    let mut content = Vec::new();
    match file.read_to_end(&mut content) {
        Ok(_) => Ok(content),
        Err(err) => Err(PathError::new("read", path, err)),
    }
}

/// The keys stand in the order in which Go writes a map.
fn message(question: &str, media_type: &str, data: &str) -> UserMessage {
    let image = json!({"data": data, "media_type": media_type, "type": "base64"});
    let content = json!([
        {"text": question, "type": "text"},
        {"source": image, "type": "image"},
    ]);
    UserMessage {
        raw: to_raw(&json!({
            "message": {"content": content, "role": "user"},
            "parent_tool_use_id": null,
            "type": "user",
        })),
    }
}

fn find_claude(fs: &Outside) -> Option<String> {
    launchenv::look_path(fs, "claude").or_else(|| {
        let home = config::user_home_dir()?;
        [".npm-global", ".local"]
            .map(|dir| filepath::join(&[&home, dir, "bin", "claude"]))
            .into_iter()
            .find(|path| fs.metadata(path).is_ok_and(|info| !info.is_dir()))
    })
}

#[derive(Default)]
struct Ended {
    model: String,
    result: Option<ResultMessage>,
    stderr: String,
    error: Option<String>,
}

async fn choose_model(query: &Query) -> Result<String, String> {
    let chosen = claude::tier_model(query, modeltiers::STANDARD).await;
    let chosen = chosen.map_err(|err| format!("{err}; name a model with --model"))?;
    let set = query.set_model(Some(&chosen)).await;
    set.map_err(|err| err.to_string())?;
    Ok(chosen)
}

async fn ask_claude(asked: &Asked, claude: String, message: UserMessage) -> Ended {
    let env = std::env::vars_os()
        .map(|(name, value)| format!("{}={}", name.to_string_lossy(), value.to_string_lossy()));
    let env: Vec<String> = env.collect();
    let stderr = Arc::new(Mutex::new(String::new()));
    let said = stderr.clone();
    let mut options = Options::default();
    options.path_to_claude_code_executable = Some(claude);
    options.env = Some(claude::identity(&env));
    options.model = Some(asked.model.clone()).filter(|model| !model.is_empty());
    options.max_turns = Some(Float(1.0));
    options.strict_mcp_config = Some(true);
    options.setting_sources = Some(Vec::new());
    options.tools = Some(ToolsOption::Names(Vec::new()));
    options.title = Some(TITLE.into());
    options.stderr = Some(Arc::new(move |line| said.lock().push_str(line)));
    let (sender, prompt) = Prompt::channel(1);
    let (ctx, _cancel) = CancelCtx::background().with_timeout(asked.timeout);
    let params = Params {
        prompt,
        options,
        host_env: None,
        spawn: None,
    };
    let query = match query::start(&Lifetime::new(), &ctx, params).await {
        Ok(query) => query,
        Err(err) => {
            return Ended {
                error: Some(err.to_string()),
                ..Ended::default()
            };
        }
    };
    let model = match asked.model.is_empty() {
        true => choose_model(&query).await,
        false => Ok(asked.model.clone()),
    };
    let model = match model {
        Ok(model) => model,
        Err(why) => {
            return Ended {
                error: Some(why),
                ..Ended::default()
            };
        }
    };
    let sent = sender.try_send(message);
    debug_assert!(sent.is_ok(), "the channel has room for one message");
    let mut ended = Ended {
        model,
        ..Ended::default()
    };
    let mut open_prompt = Some(sender);
    let mut messages = query.messages();
    while let Some(message) = messages.next().await {
        match message {
            Err(err) => ended.error = Some(err.to_string()),
            Ok(message) if ended.result.is_none() => {
                if let Some(result) = message.result() {
                    ended.result = Some(result);
                    open_prompt = None;
                }
            }
            Ok(_) => {}
        }
    }
    drop(open_prompt);
    query.settled().await;
    ended.stderr = std::mem::take(&mut *stderr.lock());
    ended
}
