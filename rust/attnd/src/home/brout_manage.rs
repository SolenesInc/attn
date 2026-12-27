//! Brout's document: how the home keeps it, and the commands that show, replace and test it.

use std::collections::BTreeMap;
use std::sync::{Arc, Weak};

use attn_adapters::brout_document::{Secrets, decode_strictly, fill, parse_document, split};
use attn_foundation::command::{
    BroutApplyArgs, BroutShowArgs, BroutTestArgs, Caller, HandlerError, Refusal, Then,
};
use attn_foundation::config;
use attn_foundation::setting::{self, RETIRED_BROUT_TYPESAFE_KEY};
use attn_protocol::{
    BroutApplyMessage, BroutDocument, BroutResultMessage, BroutTestMessage, BroutTestResult,
    BroutTestResults,
};
use attn_rt::bus::Event;
use attn_rt::golang::quote;
use attn_rt::receive::{Beside, From, PartError, Recovery, Rules, everyone};
use attn_rt::{CancelCtx, golang};
use brout::gateway::{self, Config, Provider, Secret};
use brout::golang::json;
use serde::{Deserialize, Serialize};
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;

use crate::daemon::facts::SETTING_CHANGED;
use crate::daemon::{Daemon, Features};

// A macOS keychain item takes a `security -i` line of at most 4,095 bytes (go-keyring's maxSecurityLineLen). The line
// spends 106 bytes on the command, the service and go-keyring's base64 prefix, and 48 on the item's name
// (<34-byte daemon id>/brout.secrets), which leaves 3,988 bytes of base64: 2,991 bytes of value.
const SECRETS_LIMIT: usize = 2991;

const TYPESAFE_ROUTE: &str = "typesafe/jev-latest";
const NOT_HOME: &str = "brout's document is kept at the home";

pub fn register(f: &mut Features) {
    f.commands.app(
        Daemon::brout_apply_from_app,
        Beside,
        everyone("brout gateway config is machine-wide"),
        Recovery::Served,
        Rules {
            unlogged: true,
            ..Rules::default()
        },
    );
    f.commands.app(
        Daemon::brout_test_from_app,
        Beside,
        everyone("brout gateway test is machine-wide"),
        Recovery::Served,
        Rules {
            unlogged: true,
            ..Rules::default()
        },
    );
    f.commands.machine(false, Daemon::brout_apply);
    f.commands.machine(true, Daemon::brout_test);
    f.catalog("brout show", Daemon::run_brout_show);
    f.catalog("brout apply", Daemon::run_brout_apply);
    f.catalog("brout test", Daemon::run_brout_test);
}

/// Where the gateway keeps its document: two settings of the home, one of them secret.
pub(super) struct HomeStore(pub Weak<Daemon>);

impl HomeStore {
    fn daemon(&self) -> Result<Arc<Daemon>, String> {
        let stopping = || "the daemon is stopping".to_string();
        self.0.upgrade().ok_or_else(stopping)
    }
}

impl gateway::Store for HomeStore {
    fn load(&self) -> brout::BoxFuture<'_, Result<Config, gateway::Error>> {
        Box::pin(async {
            let d = self.daemon()?;
            if !d.role.active() {
                return Ok(Config::default());
            }
            let doc = parse_document(&d.store.setting(&setting::BROUT_CONFIG.key))?;
            let key = &setting::BROUT_SECRETS.key;
            let stored = match d.home.brout.loaded_secrets() {
                Some(loaded) => loaded?,
                None => d.secrets.secret(key).await.map_err(|err| err.to_string())?,
            };
            if stored.is_empty() {
                return Ok(doc);
            }
            let secrets: Secrets = serde_json::from_str(&stored)
                .map_err(|_| format!("{key} does not hold brout's secrets as JSON"))?;
            Ok(fill(doc, &secrets))
        })
    }

    fn save(&self, doc: Config) -> brout::BoxFuture<'_, Result<(), gateway::Error>> {
        Box::pin(async move {
            self.daemon()?.save_brout_document(doc).await?;
            Ok(())
        })
    }
}

/// What an applied document became: the document now, or which field was refused and why.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct BroutApplied {
    #[serde(skip_serializing_if = "Option::is_none")]
    document: Option<BroutDocument>,
    #[serde(skip_serializing_if = "String::is_empty")]
    field: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    refusal: String,
}

impl Daemon {
    /// Answers with the secrets as they are kept.
    async fn save_brout_document(&self, doc: Config) -> Result<String, String> {
        if let Some(refusal) = self.role.refusal(NOT_HOME) {
            return Err(refusal);
        }
        let (kept, secrets) = split(doc);
        let value = match secrets.is_empty() {
            true => String::new(),
            false => golang::json(&secrets).map_err(|err| err.to_string())?,
        };
        if value.len() > SECRETS_LIMIT {
            return Err(format!(
                "brout's secrets take {} bytes, past the {SECRETS_LIMIT} bytes one macOS keychain item holds; attn keeps every key and header value in one item, so shorten or remove one",
                value.len()
            ));
        }
        let kept_secrets = self.secrets.set_secret(&setting::BROUT_SECRETS.key, &value);
        kept_secrets.await.map_err(|err| err.to_string())?;
        let text = String::from_utf8_lossy(&json::marshal(&kept)).into_owned();
        let key = &setting::BROUT_CONFIG.key;
        let set = self.store.set_setting(key, &text, Vec::new()).await;
        set.map_err(|err| err.to_string())?;
        Ok(value)
    }

    /// Makes a document of the one TypeSafe key that older builds kept. Answers with the secrets when it wrote them, also
    /// when a later step failed.
    pub(super) async fn convert_typesafe_key(
        &self,
        fetched: Option<Result<String, String>>,
    ) -> (Option<String>, Result<(), String>) {
        let key = RETIRED_BROUT_TYPESAFE_KEY;
        if !self.role.active() || self.store.setting(key).is_empty() {
            return (None, Ok(()));
        }
        let config = &setting::BROUT_CONFIG.key;
        let mut saved = None;
        if self.store.setting(config).trim().is_empty() {
            let value = match fetched {
                Some(fetched) => fetched,
                None => self
                    .secrets
                    .secret(key)
                    .await
                    .map_err(|err| err.to_string()),
            };
            let value = match value {
                Ok(value) => value,
                Err(err) => return (None, Err(err)),
            };
            if !value.is_empty() {
                let typesafe = Provider {
                    api_key: Secret::set(&value),
                    base_url: config::typesafe_url(),
                    ..Provider::default()
                };
                let doc = Config {
                    routing: vec![TYPESAFE_ROUTE.into()],
                    providers: BTreeMap::from([("typesafe".into(), typesafe)]),
                    ..Config::default()
                };
                match self.save_brout_document(doc).await {
                    Ok(secrets) => saved = Some(secrets),
                    Err(err) => return (None, Err(err)),
                }
            }
        }
        if let Err(err) = self.secrets.set_secret(key, "").await {
            return (saved, Err(err.to_string()));
        }
        let changed = [key, &setting::BROUT_SECRETS.key, config];
        let changed = changed.map(|key| Event::new(SETTING_CHANGED, key));
        if let Err(err) = self.store.delete_setting(key, changed.into()).await {
            self.logf(&format!("brout: delete {key}: {err}"));
        }
        self.logf(&format!("brout: converted {key} into {config}"));
        self.announce_committed().await;
        (saved, Ok(()))
    }

    /// Runs to its end also when the caller has gone, so that the document and what follows from it stay together.
    async fn brout_apply(
        self: Arc<Self>,
        _: CancelCtx,
        asked: BroutApplyMessage,
    ) -> Result<BroutApplied, PartError> {
        let (answer, answered) = oneshot::channel();
        let d = self.clone();
        self.life.go("broutApply", async move {
            let _ = answer.send(d.apply_brout(asked).await);
        });
        let applied = answered.await;
        applied.unwrap_or_else(|_| Err("the daemon is stopping".to_string().into()))
    }

    async fn apply_brout(
        self: &Arc<Self>,
        asked: BroutApplyMessage,
    ) -> Result<BroutApplied, PartError> {
        if let Some(refusal) = self.role.refusal(NOT_HOME) {
            return Err(refusal.into());
        }
        let brout = &self.home.brout;
        let applied = async {
            let (doc, ignored) = parse_apply(&asked)?;
            let _reloading = brout.reloading.lock().await;
            brout.gateway().apply(doc).await?;
            brout.cancel_load();
            Ok(ignored)
        };
        let ignored = match applied.await {
            Ok(ignored) => ignored,
            Err(gateway::Error {
                field: Some(field),
                message,
            }) => {
                return Ok(BroutApplied {
                    field,
                    refusal: message,
                    ..BroutApplied::default()
                });
            }
            Err(err) => return Err(err.message.into()),
        };
        for of in [&setting::BROUT_SECRETS, &setting::BROUT_CONFIG] {
            let value = self.store.setting(&of.key);
            self.apply_setting_change(&of.key, &value, false).await;
        }
        Ok(BroutApplied {
            document: Some(self.brout_document(ignored)),
            ..BroutApplied::default()
        })
    }

    fn brout_document(&self, ignored: Vec<&str>) -> BroutDocument {
        let doc = self.home.brout.gateway().config();
        let ignored: Vec<String> = ignored.into_iter().map(String::from).collect();
        BroutDocument {
            document: String::from_utf8_lossy(&json::marshal(&doc)).into_owned(),
            toml: doc.toml(),
            ignored: (!ignored.is_empty()).then_some(ignored),
        }
    }

    /// Refuses while the document could not be read, and reads it again for the next caller.
    async fn require_brout(self: &Arc<Self>) -> Result<(), String> {
        match self.brout_unavailable_reason() {
            None => Ok(()),
            Some(reason) => {
                self.retry_failed_brout_load().await;
                Err(reason)
            }
        }
    }

    async fn brout_test(
        self: Arc<Self>,
        ctx: CancelCtx,
        asked: BroutTestMessage,
    ) -> Result<BroutTestResult, PartError> {
        self.require_brout().await?;
        let caller = CancellationToken::new();
        let testing = self.home.brout.gateway().test(&caller, &asked.model);
        tokio::pin!(testing);
        let attempt = tokio::select! {
            biased;
            attempt = &mut testing => attempt,
            _ = ctx.done() => {
                caller.cancel();
                testing.await
            }
        };
        Ok(BroutTestResult {
            model: asked.model.clone(),
            status: attempt.status.into(),
            duration_ms: i64::try_from(attempt.duration.as_millis()).unwrap_or(i64::MAX),
            error: (!attempt.error.is_empty()).then_some(attempt.error),
        })
    }

    async fn brout_apply_from_app(self: Arc<Self>, from: From<Daemon>, asked: BroutApplyMessage) {
        let request_id = asked.request_id.clone().unwrap_or_default();
        let applied = self.call::<_, BroutApplied>(self.life.ctx(), asked).await;
        let (apply, error, field) = match applied {
            Ok(applied) if applied.refusal.is_empty() => (applied.document, None, None),
            Ok(refused) => (refused.document, Some(refused.refusal), Some(refused.field)),
            Err(err) => (None, Some(err.to_string()), None),
        };
        let answer = BroutResultMessage {
            request_id,
            success: error.is_none(),
            apply,
            error,
            field,
            ..BroutResultMessage::new()
        };
        self.send_to_client(&from.client, &answer);
    }

    async fn brout_test_from_app(self: Arc<Self>, from: From<Daemon>, asked: BroutTestMessage) {
        let request_id = asked.request_id.clone().unwrap_or_default();
        let tested = self
            .call::<_, BroutTestResult>(self.life.ctx(), asked)
            .await;
        let (test, error) = match tested {
            Ok(test) => (Some(test), None),
            Err(err) => (None, Some(err.to_string())),
        };
        let answer = BroutResultMessage {
            request_id,
            success: error.is_none(),
            test,
            error,
            ..BroutResultMessage::new()
        };
        self.send_to_client(&from.client, &answer);
    }

    async fn run_brout_show(
        self: Arc<Self>,
        _: CancelCtx,
        _: Caller,
        _: BroutShowArgs,
    ) -> Result<Then, HandlerError> {
        self.require_brout().await?;
        Then::answer(&self.brout_document(Vec::new()))
    }

    async fn run_brout_apply(
        self: Arc<Self>,
        ctx: CancelCtx,
        _: Caller,
        args: BroutApplyArgs,
    ) -> Result<Then, HandlerError> {
        let asked = BroutApplyMessage {
            document: args.document,
            format: "toml".into(),
            ..BroutApplyMessage::new()
        };
        let applied = self.brout_apply(ctx, asked).await?;
        if !applied.refusal.is_empty() {
            return Err(Box::new(Refusal {
                code: "invalid_config".into(),
                message: applied.refusal,
                fix: format!("Fix {} and apply the file again.", applied.field),
                arguments: false,
            }));
        }
        Then::answer(&applied.document)
    }

    async fn run_brout_test(
        self: Arc<Self>,
        ctx: CancelCtx,
        _: Caller,
        args: BroutTestArgs,
    ) -> Result<Then, HandlerError> {
        self.require_brout().await?;
        let models = match args.model.is_empty() {
            true => self.home.brout.gateway().routing(),
            false => vec![args.model],
        };
        let mut results = Vec::new();
        for model in models {
            let asked = BroutTestMessage {
                model,
                ..BroutTestMessage::new()
            };
            results.push(self.clone().brout_test(ctx.clone(), asked).await?);
        }
        Then::answer(&BroutTestResults { results })
    }
}

/// The document, and the fields of the file that say how `brout serve` runs and mean nothing here.
fn parse_apply(asked: &BroutApplyMessage) -> Result<(Config, Vec<&'static str>), gateway::Error> {
    let refused = |why: String| Err(gateway::Error::from(why));
    if asked.document.trim().is_empty() {
        return refused("the document is empty; to remove every provider and routing entry, apply a file that says routing = []".into());
    }
    match asked.format.as_str() {
        "toml" => gateway::parse_toml(asked.document.as_bytes()),
        "json" => match decode_strictly(asked.document.as_bytes()) {
            Ok(doc) => Ok((doc, Vec::new())),
            Err(why) => refused(format!("the document is not brout's JSON: {why}")),
        },
        format => refused(format!("format {} is not json or toml", quote(format))),
    }
}
