//! The cards of modules that a phone shows: the module's files and data, sent as they change, and what the person does in
//! them.

use std::collections::BTreeSet;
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

use crate::home_gateway::{
    BOARD_API, BOT_DETAILS_API, MODULE_API_2_API, MODULE_API_3_API, MODULE_API_4_API, Sent,
};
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
    /// The keys of split data that have a value here and that the phone did not ask for.
    withheld: BTreeSet<Vec<String>>,
}

#[methods]
impl PhoneCards {
    fn watch(&self, module: String, subjects: Vec<Value>, wants: Vec<Vec<String>>) {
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
        let wants = wants.into_iter().collect();
        if watched.wants.get(&module) != Some(&wants) {
            self.changes.note_changed(&module);
            watched.wants.insert(module.clone(), wants);
        }
        watched.subjects.insert(module, subjects);
        self.changes.note_changed(RESERVED_NAME);
    }

    fn unwatch(&self, module: &str) {
        let mut watched = self.watched.lock();
        watched.subjects.remove(module);
        watched.wants.remove(module);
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

    fn wants(&self, module: &str) -> BTreeSet<Vec<String>> {
        let watched = self.watched.lock();
        watched.wants.get(module).cloned().unwrap_or_default()
    }
}

#[derive(Serialize)]
struct CardChange<'a> {
    path: &'a [String],
    #[serde(skip_serializing_if = "Option::is_none")]
    value: Option<&'a RawValue>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    withheld: bool,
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

fn data_changes<'a>(held: &'a HeldCard, now: &'a HeldCard) -> Vec<CardChange<'a>> {
    let without = |path, withheld| CardChange {
        path,
        value: None,
        withheld,
    };
    let removed = held
        .data
        .keys()
        .filter(|path| !now.data.contains_key(*path));
    let given = held.withheld.difference(&now.withheld);
    let removed = removed.chain(given).map(|path| without(path, false));
    let withheld = now.withheld.difference(&held.withheld);
    let withheld = withheld.map(|path| without(path, true));
    let put = now.data.iter().filter(|(path, value)| {
        let before = held.data.get(*path);
        before.is_none_or(|before| before.get() != value.get())
    });
    let put = put.map(|(path, value)| CardChange {
        path,
        value: Some(value),
        withheld: false,
    });
    removed.chain(withheld).chain(put).collect()
}

/// The newest module API that a phone of this api draws.
fn newest_module_api(phone: i64) -> i64 {
    match phone {
        MODULE_API_4_API.. => 4,
        MODULE_API_3_API.. => 3,
        MODULE_API_2_API.. => 2,
        _ => 1,
    }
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
        ..HomeGatewayCardSource::default()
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
            conn.cards.watch(asked.module, asked.subjects, asked.wants);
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
            let changes = data_changes(held, &now);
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
        if source.manifest.api > newest_module_api(conn.api()) {
            return gone;
        }
        let wants = (conn.api() >= BOARD_API).then(|| conn.cards.wants(module));
        let (data, withheld) = self
            .module_card_data(profile, source.manifest.clone(), wants)
            .await;
        HeldCard {
            source: Some(card_source(&source, conn.api())),
            gone: false,
            data,
            withheld,
        }
    }

    /// The module's data for a phone, and the keys of split data left out because `wants` does not name them. With no
    /// `wants` nothing is left out.
    async fn module_card_data(
        self: &Arc<Self>,
        profile: &str,
        manifest: Manifest,
        wants: Option<BTreeSet<Vec<String>>>,
    ) -> (HeldData, BTreeSet<Vec<String>>) {
        let profile = profile.to_owned();
        let read = self.with_module_data(move |d, fs, trees| {
            let module = &manifest.name;
            let mut data = CardData::new(d);
            let mut withheld = BTreeSet::new();
            let tree = match trees.tree(d, fs, &profile, &manifest) {
                Ok(tree) => tree,
                Err(err) => {
                    d.logf(&format!("Home Gateway: data of module {module}: {err}"));
                    return (data.held, withheld);
                }
            };
            for (name, value) in &tree.0 {
                let items = value.as_object().filter(|items| !items.is_empty());
                let Some(items) = items else {
                    data.put_path(vec![module.clone(), name.clone()], &raw(value));
                    continue;
                };
                let is_split = manifest.data_named(name).is_some_and(|data| data.split);
                let wants = wants.as_ref().filter(|_| is_split);
                for (key, item) in items {
                    let path = vec![module.clone(), name.clone(), key.clone()];
                    let parts = item.as_object().filter(|parts| !parts.is_empty());
                    let (Some(wants), Some(parts)) = (wants, parts) else {
                        data.put_path(path, &raw(item));
                        continue;
                    };
                    if !wants.contains(&path[1..]) {
                        withheld.insert(path);
                        continue;
                    }
                    for (part, value) in parts {
                        let mut path = path.clone();
                        path.push(part.clone());
                        data.put_path(path, &raw(value));
                    }
                }
            }
            (data.held, withheld)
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
        let ran = self.run_module_command(self.life.ctx(), &person, profile.as_str(), call);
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
