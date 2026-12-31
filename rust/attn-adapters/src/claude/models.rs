use std::cmp::Ordering;
use std::sync::Arc;

use attn_claude_sdk::claudesdk::query::{self, Prompt, Query, StartupParams};
use attn_claude_sdk::claudesdk::{
    self, AppliedSettings, FLOOR, Options, PINNED, Raw, Record, ToolsOption,
};
use attn_foundation::modeltiers;
use attn_harness::harness::{
    Host, ModelDiscoverer, Models, discover_models, executable_stamp, resolve_executable, user_env,
};
use attn_harness::{Error, Scratch};
use attn_protocol::{HarnessModel, ModelCapabilitySupport};
use attn_rt::{CancelCtx, files, gojson};
use futures_util::future::BoxFuture;
use parking_lot::Mutex;
use serde_json::value::RawValue;

use super::harness::{CLAUDE_DEFAULT_EXECUTABLE, CLAUDE_EXECUTABLE_ENV_VAR};
use super::identity::identity;
use crate::release;

gojson::from_json! {
    #[derive(Clone)]
    pub struct ClaudeModelInfo {
        pub(super) value: String,
        #[serde(rename = "resolvedModel")]
        pub(super) resolved_model: String,
        #[serde(rename = "displayName")]
        pub(super) display_name: String,
        pub(super) description: String,
        #[serde(rename = "supportsEffort")]
        pub(super) supports_effort: Option<bool>,
        #[serde(rename = "supportedEffortLevels")]
        pub(super) supported_effort_levels: Vec<String>,
    }

    struct ClaudeInitialized {
        claude_code_version: String,
        account: Account,
    }

    /// Who the initialize answer says the CLI runs as, as sdk.d.ts's AccountInfo names it.
    #[derive(Clone, PartialEq, Eq)]
    pub struct Account {
        pub email: String,
        pub organization: String,
        #[serde(rename = "tokenSource")]
        pub token_source: String,
        #[serde(rename = "apiKeySource")]
        pub api_key_source: String,
        #[serde(rename = "apiProvider")]
        pub api_provider: String,
    }
}

/// Runs the CLI, and gives what it said before discovery failed too.
async fn discover_claude_models(
    ctx: &CancelCtx,
    host: &dyn Host,
    executable: &str,
    dir: &str,
) -> (ClaudeCatalog, Result<(), claudesdk::Error>) {
    let mut catalog = ClaudeCatalog::default();
    let (ctx, _ends_with_the_caller) = ctx.with_cancel();
    let (configured, default) = (executable, CLAUDE_DEFAULT_EXECUTABLE);
    let mut options = Options::default();
    options.path_to_claude_code_executable = Some(resolve_executable(
        CLAUDE_EXECUTABLE_ENV_VAR,
        configured,
        default,
    ));
    options.cwd = Some(dir.into());
    options.env = Some(identity(&user_env(host).await));
    options.strict_mcp_config = Some(true);
    options.mcp_servers = Some(Record::default());
    options.tools = Some(ToolsOption::Names(Vec::new()));
    options.persist_session = Some(false);
    options.settings = RawValue::from_string(r#"{"disableAllHooks":true}"#.into()).ok();
    let params = StartupParams {
        options,
        ..StartupParams::default()
    };
    let warm = match query::startup(host.life(), &ctx, params).await {
        Ok(warm) => warm,
        Err(err) => return (catalog, Err(err)),
    };
    let (_prompts, prompt) = Prompt::channel(1);
    let read = catalog.read(&warm.query(prompt)).await;
    warm.close().await;
    (catalog, read)
}

fn refuse_below_floor(version: &str) -> Result<(), claudesdk::Error> {
    if release::compare(version, FLOOR) != Ordering::Less {
        return Ok(());
    }
    Err(claudesdk::Error::TooOld {
        found: match version {
            "" => "of unknown version".into(),
            version => version.into(),
        },
        floor: FLOOR.into(),
    })
}

#[derive(Clone, Default)]
pub(super) struct ClaudeCatalog {
    pub(super) models: Vec<ClaudeModelInfo>,
    pub(super) applied: AppliedSettings,
    pub(super) version: String,
    pub(super) account: Account,
}

impl ClaudeCatalog {
    async fn read(&mut self, query: &Query) -> Result<(), claudesdk::Error> {
        let initialized = query.initialization_result().await?;
        let answer: ClaudeInitialized =
            read_answer(initialized.raw.as_ref(), "initialize answer".into())?;
        self.version = answer.claude_code_version;
        self.account = answer.account;
        refuse_below_floor(&self.version)?;
        for (at, model) in query.supported_models().await?.iter().enumerate() {
            let named = format!("model {}", at + 1);
            self.models.push(read_answer(Some(&model.raw), named)?);
        }
        self.applied = query.settings().await.unwrap_or_default();
        Ok(())
    }
}

fn read_answer<T: serde::de::DeserializeOwned>(
    raw: Option<&Raw>,
    named: String,
) -> Result<T, claudesdk::Error> {
    let failed = |err| claudesdk::Error::Other(format!("read Claude Code's {named}: {err}"));
    gojson::parse(raw.map_or("", |raw| raw.get()).as_bytes()).map_err(failed)
}

const FIRST_PARTY: &str = "firstParty";
const NO_CREDENTIALS: &str = "none";

impl Account {
    /// The CLI has a way to reach a model: a sign-in, an API key, or a provider other than Anthropic's own, which signs in
    /// outside Claude Code. Claude Code 2.1.353 with no sign-in and no key answers tokenSource "none", no apiKeySource and
    /// apiProvider "firstParty".
    pub fn signed_in(&self) -> bool {
        let elsewhere = !self.api_provider.is_empty() && self.api_provider != FIRST_PARTY;
        elsewhere || self.signs_out() || named(&self.api_key_source)
    }

    /// claude auth logout has a sign-in to end. Claude Code 2.1.353 signed in through claude.ai answers its email,
    /// organization and subscriptionType with no tokenSource (oma, 2026-12-20); signed in with CLAUDE_CODE_OAUTH_TOKEN, it
    /// names that tokenSource.
    pub fn signs_out(&self) -> bool {
        named(&self.token_source) || !self.email.is_empty() || !self.organization.is_empty()
    }

    pub fn label(&self) -> String {
        if !self.email.is_empty() {
            return self.email.clone();
        }
        if !self.organization.is_empty() {
            return self.organization.clone();
        }
        match named(&self.api_key_source) {
            true => format!("API key from {}", self.api_key_source),
            false => String::new(),
        }
    }
}

fn named(source: &str) -> bool {
    !source.is_empty() && source != NO_CREDENTIALS
}

/// What discovery found the last time it ran a CLI: its version and account, or why attn refuses it.
#[derive(Clone, Debug, Default)]
pub struct Found {
    pub executable: String,
    pub version: String,
    pub account: Account,
    pub err: Option<claudesdk::Error>,
}

impl Found {
    /// The line that a harness's health shows for what discovery found: attn's floor and the pinned pair beside the version
    /// found, or the refusal of a CLI below the floor.
    pub fn health(&self) -> String {
        if let Some(old @ claudesdk::Error::TooOld { .. }) = &self.err {
            return old.to_string();
        }
        if self.version.is_empty() {
            return String::new();
        }
        let (cli, sdk) = (PINNED.cli, PINNED.sdk);
        format!(
            "{} is Claude Code {}; attn drives Claude Code {FLOOR} or newer and verified Claude Code {cli} with Agent SDK {sdk}",
            self.executable, self.version
        )
    }
}

/// The last CLI that discovery ran, under the stamp of its file.
#[derive(Default)]
pub(super) struct DiscoveredCli(Mutex<(String, Found)>);

impl DiscoveredCli {
    fn record(
        &self,
        executable: &str,
        binary: String,
        catalog: &ClaudeCatalog,
        err: Option<claudesdk::Error>,
    ) -> Found {
        let found = Found {
            executable: executable.into(),
            version: catalog.version.clone(),
            account: catalog.account.clone(),
            err,
        };
        *self.0.lock() = (binary, found.clone());
        found
    }

    async fn of(&self, executable: &str) -> Option<Found> {
        let (binary, found) = self.0.lock().clone();
        let current = !binary.is_empty() && binary == stamp(executable).await;
        current.then_some(found)
    }

    pub(super) async fn health_of(&self, executable: &str) -> String {
        let found = self.of(executable).await;
        found.map_or_else(String::new, |found| found.health())
    }
}

async fn stamp(executable: &str) -> String {
    let executable = executable.to_string();
    files::outside(move |fs| executable_stamp(fs, &executable)).await
}

pub(super) struct ClaudeModelDiscoverer {
    pub(super) host: Arc<dyn Host>,
    pub(super) cli: Arc<DiscoveredCli>,
}

impl ClaudeModelDiscoverer {
    async fn run(
        &self,
        ctx: &CancelCtx,
        executable: &str,
        dir: &str,
    ) -> (Found, Result<ClaudeCatalog, claudesdk::Error>) {
        let binary = stamp(executable).await;
        let (catalog, read) = discover_claude_models(ctx, &*self.host, executable, dir).await;
        let err = read.as_ref().err().cloned();
        let found = self.cli.record(executable, binary, &catalog, err);
        (found, read.map(|()| catalog))
    }
}

impl ModelDiscoverer for ClaudeModelDiscoverer {
    fn discover_harness_models<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        executable: &'a str,
        dir: &'a str,
    ) -> BoxFuture<'a, Result<Vec<HarnessModel>, Error>> {
        Box::pin(async move {
            let (_, catalog) = self.run(ctx, executable, dir).await;
            Ok(claude_harness_models(&catalog?))
        })
    }
}

/// A claude that a Claude chat runs, as its last discovery found it.
#[derive(Clone)]
pub struct Cli(Arc<ClaudeModelDiscoverer>);

impl Cli {
    pub fn new(host: Arc<dyn Host>) -> Cli {
        let cli = Arc::default();
        Cli(Arc::new(ClaudeModelDiscoverer { host, cli }))
    }

    pub async fn models(&self, ctx: &CancelCtx, executable: &str) -> Result<Models, Error> {
        discover_models(ctx, &*self.0, executable).await
    }

    /// Runs discovery on the executable again and records what it found. What it found says why it failed too.
    pub async fn discover(&self, ctx: &CancelCtx, executable: &str) -> Result<Found, Error> {
        let dir = Scratch::dir("attn-model-discovery-").await?;
        let (found, _) = self.0.run(ctx, executable, dir.path()).await;
        dir.remove().await;
        Ok(found)
    }

    /// What the last discovery of the file that the executable names now found, if it ran on that file.
    pub async fn found(&self, executable: &str) -> Option<Found> {
        self.0.cli.of(executable).await
    }
}

/// The first model of the tier that the running CLI lists, by the rules that attn ships.
pub async fn tier_model(query: &Query, tier: &str) -> Result<String, Error> {
    let mut catalog = ClaudeCatalog::default();
    catalog.read(query).await?;
    let of_tier = |model: &HarnessModel| {
        let key = modeltiers::Key {
            model: model.id.clone(),
            ..modeltiers::Key::default()
        };
        modeltiers::assign(&modeltiers::Overrides::new(), &key, "").tier == tier
    };
    let listed = claude_harness_models(&catalog);
    match listed.into_iter().find(of_tier) {
        Some(model) => Ok(model.id),
        None => Err(format!("Claude Code lists no {tier} model").into()),
    }
}

const CLAUDE_RECOMMENDED: &str = "default";

impl ClaudeModelInfo {
    fn versioned_name(&self) -> String {
        let name = &self.display_name;
        let described = self.description.split(" · ").next().unwrap_or_default();
        match !name.contains(|c: char| c.is_ascii_digit())
            && described.starts_with(&format!("{name} "))
        {
            true => described.into(),
            false => name.clone(),
        }
    }

    fn exact_id(&self) -> String {
        exact_model_id(&self.value, &self.resolved_model)
    }
}

/// Whether the CLI, which leaves a variant such as [1m] out of what it reports, says that it runs the model.
pub fn runs_model(reported: &str, id: &str) -> bool {
    id == reported || id.split('[').next() == Some(reported)
}

/// The ids by which attn names what the CLI lists.
pub fn listed_ids(models: Vec<ClaudeModelInfo>) -> Vec<String> {
    let catalog = ClaudeCatalog {
        models,
        ..ClaudeCatalog::default()
    };
    let listed = claude_harness_models(&catalog).into_iter();
    listed.map(|model| model.id).collect()
}

/// The version that a model the CLI lists runs, with the variant that only the listed value names.
fn exact_model_id(value: &str, resolved: &str) -> String {
    if resolved.is_empty() {
        return value.into();
    }
    let variant = value.find('[').map_or("", |at| &value[at..]);
    match resolved.ends_with(variant) {
        true => resolved.into(),
        false => format!("{resolved}{variant}"),
    }
}

pub(super) fn claude_harness_models(catalog: &ClaudeCatalog) -> Vec<HarnessModel> {
    let effort = &catalog.applied.effort;
    let harness_model = |model: &ClaudeModelInfo| {
        let levels = &model.supported_effort_levels;
        let support = match model.supports_effort {
            _ if !levels.is_empty() => ModelCapabilitySupport::Supported,
            Some(true) => ModelCapabilitySupport::Supported,
            Some(false) => ModelCapabilitySupport::Unsupported,
            None => ModelCapabilitySupport::Unknown,
        };
        let offered = levels.is_empty() || levels.contains(effort);
        let applies =
            !effort.is_empty() && support != ModelCapabilitySupport::Unsupported && offered;
        HarnessModel {
            harness: "claude".into(),
            id: model.exact_id(),
            name: model.versioned_name(),
            description: model.description.clone(),
            effort_support: support,
            effort_levels: levels.clone(),
            access: ModelCapabilitySupport::Unknown,
            default_effort: applies.then(|| effort.clone()),
            ..HarnessModel::default()
        }
    };
    let (recommended, named): (Vec<_>, Vec<_>) =
        (catalog.models.iter()).partition(|model| model.value == CLAUDE_RECOMMENDED);
    let mut result: Vec<HarnessModel> = Vec::new();
    for model in named {
        let shown = harness_model(model);
        if result.iter().all(|listed| listed.id != shown.id) {
            result.push(shown);
        }
    }
    for model in recommended {
        let shown = harness_model(model);
        if !model.resolved_model.is_empty() && result.iter().all(|listed| listed.id != shown.id) {
            let name = shown.id.clone();
            result.insert(0, HarnessModel { name, ..shown });
        }
    }
    let runs = &catalog.applied.model;
    let applied = (result.iter().position(|model| model.id == *runs))
        .or_else(|| result.iter().position(|model| runs_model(runs, &model.id)));
    if let Some(applied) = applied.filter(|_| !runs.is_empty()) {
        result[applied].default = Some(true);
    }
    result
}
