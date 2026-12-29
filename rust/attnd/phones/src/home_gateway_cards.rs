//! The cards of modules that a phone shows: the module's files and data, sent as they change, and what the person does in
//! them.

use std::sync::Arc;

use attn_foundation::command::{Caller, HandlerError};
use attn_foundation::setting::MODULES_ENABLED;
use attn_links::homegateway::*;
use attn_modules::modules::{Manifest, Place, RESERVED_NAME, Source, decode_value, wire_files};
use attn_rt::gojson::Decoded;
use attn_rt::golang;
use serde::Serialize;
use serde_json::Value;
use serde_json::value::RawValue;

use crate::home_gateway::{BOT_DETAILS_API, Sent};
use crate::home_gateway_card_data::{CardData, HeldData};
use crate::prelude::*;
use attnd_base::asks::reading::some_text;
use attnd_base::modules::module_commands::{ModuleCall, argument_object};
use attnd_base::modules::module_data::raw;
use attnd_base::phones::home_gateway_commands::{Address, NOTHING, frame_of};
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;
use attnd_state::phones::home_gateway::PhoneConn;
use attnd_state::phones::home_gateway_cards::{CardResult, PhoneCards};

/// What a phone was sent of a module.
#[derive(Default)]
pub struct HeldCard {
    source: Option<HomeGatewayCardSource>,
    gone: bool,
    data: HeldData,
}

#[methods]
impl PhoneCards {
    fn watch(&self, module: String, subjects: Vec<Value>) {
        let mut watched = self.watched.lock();
        if watched.subjects.is_empty() {
            watched.fresh.insert(RESERVED_NAME.into());
            self.changes.hold(RESERVED_NAME);
        }
        if !watched.subjects.contains_key(&module) {
            watched.fresh.insert(module.clone());
            self.changes.hold(&module);
            self.changes.note_changed(&module);
        }
        watched.subjects.insert(module, subjects);
        self.changes.note_changed(RESERVED_NAME);
    }

    fn unwatch(&self, module: &str) {
        let mut watched = self.watched.lock();
        watched.subjects.remove(module);
        self.changes.release(module);
        if watched.subjects.is_empty() {
            self.changes.release(RESERVED_NAME);
        }
    }

    fn take_fresh(&self, module: &str) -> bool {
        self.watched.lock().fresh.remove(module)
    }

    fn subjects_shown(&self) -> Vec<Value> {
        let watched = self.watched.lock();
        watched.subjects.values().flatten().cloned().collect()
    }
}

#[derive(Serialize)]
struct CardChange<'a> {
    path: &'a [String],
    #[serde(skip_serializing_if = "Option::is_none")]
    value: Option<&'a RawValue>,
}

/// `HomeGatewayModuleChanged`, with its values as they are kept.
#[derive(Serialize)]
struct CardChanged<'a> {
    changes: Vec<CardChange<'a>>,
    event: String,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    gone: bool,
    module: &'a str,
    reset: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    source: Option<&'a HomeGatewayCardSource>,
}

fn data_changes<'a>(held: &'a HeldData, now: &'a HeldData) -> Vec<CardChange<'a>> {
    let removed = held.keys().filter(|path| !now.contains_key(*path));
    let removed = removed.map(|path| CardChange { path, value: None });
    let put = now.iter().filter(|(path, value)| {
        let before = held.get(*path);
        before.is_none_or(|before| before.get() != value.get())
    });
    let put = put.map(|(path, value)| CardChange {
        path,
        value: Some(value),
    });
    removed.chain(put).collect()
}

fn card_source(source: &Source, api: i64) -> HomeGatewayCardSource {
    let files = wire_files(&source.files).into_iter();
    let screens = source.manifest.screens.iter();
    let screens = screens.filter(|screen| match screen.place {
        Place::Chat => true,
        Place::Tile => api >= BOT_DETAILS_API,
        _ => false,
    });
    HomeGatewayCardSource {
        version: source.version,
        files: files
            .map(|(name, content)| (name, content.into()))
            .collect(),
        screens: screens
            .map(|screen| HomeGatewayCardScreen {
                name: screen.name.clone(),
                script: some_text(&screen.script),
                surface: some_text(&screen.surface),
            })
            .collect(),
        local_data: Vec::new(),
    }
}

/// The outcome of what a card did.
pub fn ended<T>(done: Result<T, HandlerError>) -> CardResult {
    let outcome = match done {
        Ok(_) => HOME_GATEWAY_ACTION_OUTCOME_OK,
        Err(_) => HOME_GATEWAY_ACTION_OUTCOME_REFUSED,
    };
    CardResult {
        outcome: Some(outcome.into()),
        reason: done.err().map(|err| err.to_string()),
        ..CardResult::new()
    }
}

fn module_result_unread(to: Address, why: String) -> Option<Vec<u8>> {
    let unread = CardResult {
        request_id: to.request_id.0,
        ..ended::<()>(Err(why.into()))
    };
    frame_of(&unread).ok()
}

fn person(conn: &PhoneConn) -> Caller {
    Caller {
        profile: conn.phone.profile_id.clone(),
        ..Caller::default()
    }
}

pub fn register(f: &mut Features) {
    f.gateway("card_watch", NOTHING, |_, conn, asked| async move {
        let asked: HomeGatewayCardWatch = asked;
        if asked.module != RESERVED_NAME {
            conn.cards.watch(asked.module, asked.subjects);
        }
        Ok(())
    });
    f.gateway("card_unwatch", NOTHING, |_, conn, asked| async move {
        let asked: HomeGatewayCardUnwatch = asked;
        conn.cards.unwatch(&asked.module);
        Ok(())
    });
    f.gateway(
        "module_write",
        module_result_unread,
        |d, conn, asked| async move {
            let asked: HomeGatewayModuleWrite = asked;
            let request_id = asked.request_id.clone();
            let written = d.home_gateway_module_write(&conn, asked).await;
            conn.answer_card(request_id, ended(written));
            Ok(())
        },
    );
    f.gateway(
        "module_run",
        module_result_unread,
        |d, conn, asked| async move {
            let asked: HomeGatewayModuleRun = asked;
            let life = d.life.clone();
            life.go("homeGatewayModuleRun", async move {
                let request_id = asked.request_id.clone();
                let ran = match asked.command.contains('.') {
                    true => d.run_card_command(&conn, asked).await,
                    false => d.run_own_command(&conn, asked).await,
                };
                let result = ran.unwrap_or_else(|err| ended::<()>(Err(err)));
                conn.answer_card(request_id, result);
            });
            Ok(())
        },
    );
}

#[methods]
impl PhoneConn {
    /// Queues an answer behind the changes that the card made.
    fn answer_card(&self, request_id: String, result: CardResult) {
        let _ = self.card_results.send(CardResult {
            request_id,
            ..result
        });
    }
}

#[methods]
impl Daemon {
    /// Sends the cards that show the module to the phones again.
    pub fn card_module_changed(&self, module: &str) {
        self.phones.conns.card_changed(module);
    }

    /// Sends every card of a module to the phones again.
    pub fn every_card_module_changed(&self) {
        self.phones.conns.every_card_changed();
    }

    pub async fn home_gateway_send_card_changes(
        self: &Arc<Self>,
        conn: &PhoneConn,
        sent: &mut Sent,
    ) -> Result<(), String> {
        for module in conn.cards.changes.take_changed() {
            if conn.cards.take_fresh(&module) {
                sent.cards.remove(&module);
            }
            let now = self.card_now(conn, &module).await;
            let holds = sent.cards.contains_key(&module);
            let held = sent.cards.entry(module.clone()).or_default();
            let changes = data_changes(&held.data, &now.data);
            let source = now.source.as_ref();
            let source = source.filter(|source| held.source.as_ref() != Some(source));
            let is_new = !holds || source.is_some() || !changes.is_empty() || held.gone != now.gone;
            let frame = is_new.then(|| {
                frame_of(&CardChanged {
                    changes,
                    event: HomeGatewayModuleChanged::new().event,
                    gone: now.gone,
                    module: &module,
                    reset: !holds,
                    source,
                })
            });
            let frame = frame.transpose()?;
            *held = now;
            if let Some(frame) = frame {
                conn.send_frame(&frame).await?;
            }
        }
        Ok(())
    }

    /// Sends what the card changed before its outcome.
    pub async fn home_gateway_send_card_changes_then_result(
        self: &Arc<Self>,
        conn: &PhoneConn,
        sent: &mut Sent,
        result: &CardResult,
    ) -> Result<(), String> {
        self.home_gateway_send_card_changes(conn, sent).await?;
        conn.send(result).await
    }

    async fn card_now(self: &Arc<Self>, conn: &PhoneConn, module: &str) -> HeldCard {
        let profile = &conn.phone.profile_id;
        let gone = HeldCard {
            gone: true,
            ..HeldCard::default()
        };
        if !self.on(&MODULES_ENABLED) {
            return gone;
        }
        if module == RESERVED_NAME {
            let subjects = conn.cards.subjects_shown();
            return HeldCard {
                data: self.attn_card_data(profile, &subjects).await,
                ..HeldCard::default()
            };
        }
        let Ok(source) = self.running_module(profile, module).await else {
            return gone;
        };
        HeldCard {
            source: Some(card_source(&source, conn.api())),
            gone: false,
            data: self.module_card_data(profile, source.manifest).await,
        }
    }

    async fn module_card_data(self: &Arc<Self>, profile: &str, manifest: Manifest) -> HeldData {
        let profile = profile.to_owned();
        let read = self.with_module_data(move |d, fs, trees| {
            let module = &manifest.name;
            let mut data = CardData::new(d);
            let tree = match trees.tree(d, fs, &profile, &manifest) {
                Ok(tree) => tree,
                Err(err) => {
                    d.logf(&format!("Home Gateway: data of module {module}: {err}"));
                    return data.held;
                }
            };
            for (name, value) in &tree.0 {
                let items = value.as_object().filter(|items| !items.is_empty());
                let Some(items) = items else {
                    data.put_path(vec![module.clone(), name.clone()], &raw(value));
                    continue;
                };
                for (key, item) in items {
                    let path = vec![module.clone(), name.clone(), key.clone()];
                    let parts = item.as_object().filter(|parts| {
                        !parts.is_empty() && parts.values().all(|part| part.as_object().is_some())
                    });
                    let Some(parts) = parts else {
                        data.put_path(path, &raw(item));
                        continue;
                    };
                    for (part, value) in parts {
                        let mut path = path.clone();
                        path.push(part.clone());
                        data.put_path(path, &raw(value));
                    }
                }
            }
            data.held
        });
        read.await
    }

    async fn home_gateway_module_write(
        self: &Arc<Self>,
        conn: &PhoneConn,
        asked: HomeGatewayModuleWrite,
    ) -> Result<(), HandlerError> {
        let value = match &asked.value {
            Value::Null => None,
            value => Some(decode_value(golang::json(&Decoded(value))?.as_bytes())?),
        };
        self.write_module_data(&person(conn), &asked.module, asked.path, value)
            .await?;
        Ok(())
    }

    async fn run_own_command(
        self: &Arc<Self>,
        conn: &PhoneConn,
        asked: HomeGatewayModuleRun,
    ) -> Result<CardResult, HandlerError> {
        let person = person(conn);
        let profile = self.modules_profile(&person).await?;
        let args = Value::Object(asked.args.into_iter().collect());
        let call = ModuleCall {
            module: asked.module,
            command: asked.command,
            run_id: asked.run_id,
            args: argument_object(&golang::json(&Decoded(&args))?)?,
            tile: None,
        };
        let ran = self.run_module_command(self.life.ctx(), &person, &profile, call);
        let ran = ran.await?;
        let result = ran.result.map(|result| serde_json::from_str(result.get()));
        Ok(CardResult {
            outcome: Some(ran.outcome),
            reason: ran.reason,
            result: result.transpose()?.unwrap_or_default(),
            ..CardResult::new()
        })
    }
}
