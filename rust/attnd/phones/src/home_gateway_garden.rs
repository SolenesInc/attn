//! The garden on a phone: the seeds of its profile, one seed in full, and what the user changes there.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use attn_documents::attndoc::json::Value;
use attn_documents::attndoc::{Block, BlockOp, apply_ops, marshal_canonical, parse_strict};
use attn_documents::livedoc::{Author, AuthorKind};
use attn_foundation::setting::ATTN_DOCS_ENABLED;
use attn_garden::garden::{Ask, Seed, SeedBody, Verb, blockers, body_sha256, closed, parent_of};
use attn_links::homegateway::*;
use attn_network::cloudlink::MAX_MESSAGE_BYTES;
use attn_protocol::go_values::{
    DOC_MAX_LIMIT, EDGE_PART_OF, REFUSAL_CONFLICT, REFUSAL_INVALID_INPUT, REFUSAL_NOT_FOUND,
    STATUS_GROWING, STATUS_HARVESTED, STATUS_PARKED, STATUS_PLANTED, STATUS_WITHERED,
};
use attn_protocol::{GardenSearchMessage, SeedEdge, SeedWaitView, SessionID};
use attn_rt::golang::{parse_rfc3339, quote};
use base64::Engine;
use base64::prelude::BASE64_STANDARD;

use crate::home_gateway::{ATTN_DOC_API, Sent, WAIT_API};
use crate::home_gateway_asks::{IMAGE_CHUNK_BYTES, gateway_time};
use crate::prelude::*;
use attnd_base::documents::doc_backing::seed_backing_hash;
use attnd_base::garden::error::{Error, Result, no_such_seed, refuse};
use attnd_base::garden::notes::NewNote;
use attnd_base::garden::read::GardenRead;
use attnd_base::garden::transitions::MoveAsked;
use attnd_base::garden::wait_moves::WaitAsked;
use attnd_base::phones::home_gateway_commands::{
    frame_of, garden_search_unread, seed_get_unread, seed_lookup_unread, seed_result_unread,
};
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;
use attnd_state::phones::home_gateway::PhoneConn;

const CLOSED_SEED_SHOWN_FOR: Duration = Duration::from_hours(24);

pub fn register(f: &mut Features) {
    f.gateway("seed_get", seed_get_unread, |d, conn, asked| async move {
        d.home_gateway_seed_get(&conn, asked).await
    });
    f.gateway(
        "seed_lookup",
        seed_lookup_unread,
        |d, conn, asked| async move { d.home_gateway_seed_lookup(&conn, asked).await },
    );
    f.gateway(
        "garden_search",
        garden_search_unread,
        |d, conn, asked| async move { d.home_gateway_garden_search(&conn, asked).await },
    );
    f.gateway(
        "seed_body_get",
        seed_get_unread,
        |d, conn, asked| async move { d.home_gateway_seed_body_get(&conn, asked).await },
    );
    f.gateway(
        "seed_block_toggle",
        seed_result_unread,
        |d, conn, asked: HomeGatewaySeedBlockToggle| async move {
            let (request, seed) = (asked.request_id.clone(), asked.seed_id.clone());
            let toggled = d.home_gateway_toggle_seed_block(&conn, asked).await;
            send_seed_result(&conn, request, seed, toggled.map(Some)).await
        },
    );
    f.gateway(
        "seed_note",
        seed_result_unread,
        |d, conn, asked: HomeGatewaySeedNoteCommand| async move {
            let noted = d
                .home_gateway_note_seed(&conn, &asked.seed_id, &asked.body)
                .await;
            send_seed_result(&conn, asked.request_id, asked.seed_id, noted.map(|()| None)).await
        },
    );
    f.gateway(
        "seed_move",
        seed_result_unread,
        |d, conn, asked: HomeGatewaySeedMove| async move {
            let moved = d.home_gateway_move_seed(&conn, &asked).await;
            send_seed_result(&conn, asked.request_id, asked.seed_id, moved.map(|()| None)).await
        },
    );
    f.gateway(
        "seed_wait_end",
        seed_result_unread,
        |d, conn, asked: HomeGatewaySeedWaitEndCommand| async move {
            let ended = d.home_gateway_end_seed_wait(&conn, &asked).await;
            send_seed_result(&conn, asked.request_id, asked.seed_id, ended.map(|()| None)).await
        },
    );
}

/// Answers a change of a seed, with the stamp that its body has now when the change was to the body.
async fn send_seed_result(
    conn: &PhoneConn,
    request_id: String,
    seed_id: String,
    done: Result<Option<String>>,
) -> std::result::Result<(), String> {
    let (body_doc_sha256, error) = match done {
        Ok(stamp) => (stamp, None),
        Err(err) => (None, Some(err.to_string())),
    };
    conn.send(&HomeGatewaySeedResult {
        request_id,
        seed_id,
        body_doc_sha256,
        error,
        ..HomeGatewaySeedResult::new()
    })
    .await
}

async fn send_seed_error(
    conn: &PhoneConn,
    request_id: String,
    message: String,
) -> std::result::Result<(), String> {
    conn.send(&HomeGatewaySeedError {
        request_id,
        message,
        ..HomeGatewaySeedError::new()
    })
    .await
}

async fn send_packed(
    conn: &PhoneConn,
    mut seeds: &[HomeGatewaySeed],
) -> std::result::Result<(), String> {
    while !seeds.is_empty() {
        let mut count = seeds.len();
        let frame = loop {
            let frame = frame_of(&HomeGatewayGardenSeeds {
                seeds: seeds[..count].to_vec(),
                ..HomeGatewayGardenSeeds::new()
            })?;
            if frame.len() <= MAX_MESSAGE_BYTES || count == 1 {
                break frame;
            }
            count /= 2;
        };
        conn.send_frame(&frame).await?;
        seeds = &seeds[count..];
    }
    Ok(())
}

fn status_of(status: &str) -> &'static str {
    match status {
        STATUS_PLANTED => HOME_GATEWAY_SEED_STATUS_PLANTED,
        STATUS_GROWING => HOME_GATEWAY_SEED_STATUS_GROWING,
        STATUS_PARKED => HOME_GATEWAY_SEED_STATUS_PARKED,
        STATUS_HARVESTED => HOME_GATEWAY_SEED_STATUS_HARVESTED,
        STATUS_WITHERED => HOME_GATEWAY_SEED_STATUS_WITHERED,
        _ => HOME_GATEWAY_SEED_STATUS_UNKNOWN,
    }
}

fn plot_of(edges: &[SeedEdge]) -> Option<String> {
    let plot = edges.iter().find(|edge| edge.kind == EDGE_PART_OF);
    plot.map(|edge| edge.to.clone())
}

fn check_state_of(state: &str) -> &'static str {
    match state {
        "open" => HOME_GATEWAY_CHECK_STATE_OPEN,
        "reported" => HOME_GATEWAY_CHECK_STATE_REPORTED,
        "confirmed" => HOME_GATEWAY_CHECK_STATE_CONFIRMED,
        "rejected" => HOME_GATEWAY_CHECK_STATE_REJECTED,
        _ => HOME_GATEWAY_CHECK_STATE_UNKNOWN,
    }
}

fn gateway_wait(view: SeedWaitView) -> HomeGatewaySeedWait {
    let conditions = view.conditions.into_iter();
    let conditions = conditions.map(|condition| HomeGatewayWaitCondition {
        kind: condition.kind.as_str().to_owned(),
        target: condition.target,
    });
    HomeGatewaySeedWait {
        note: view.note,
        deadline: gateway_time(&view.deadline),
        conditions: conditions.collect(),
        wakes: view.wakes.as_str().to_owned(),
        resume_blocked: view.resume_blocked,
        tender_session: view.tender.map(|tender| tender.label),
        check: view.check.map(|check| HomeGatewayWakeCheck {
            state: check.state.as_str().to_owned(),
            reason: check.reason,
        }),
        ended: view.ended.map(|end| HomeGatewayWaitEnd {
            at: gateway_time(&end.at),
            cause: end.cause.as_str().to_owned(),
            detail: end.detail,
            woke: end.woke.map(|woke| woke.name),
        }),
    }
}

/// The body as its blocks are stored, or as they would be.
fn doc_json(body: &SeedBody) -> Result<String> {
    match &body.doc {
        Some(doc) => Ok(doc.json.clone()),
        None => marshal_canonical(&body.resolve_doc()).map_err(Error::Other),
    }
}

/// Drops the oldest log entries, then the body, until the seed fits one message.
fn detail_frame(mut detail: HomeGatewaySeedDetail) -> std::result::Result<Vec<u8>, String> {
    let log = std::mem::take(&mut detail.log);
    loop {
        if let Some(frame) = newest_log_that_fits(&mut detail, &log)? {
            return Ok(frame);
        }
        let limit = Some(MAX_MESSAGE_BYTES as i64);
        if let Some(raw) = detail.body_doc_json.take().filter(|raw| !raw.is_empty()) {
            detail.body_doc_too_large_bytes = Some(raw.len() as i64);
            detail.max_frame_bytes = limit;
        } else if !detail.body.is_empty() {
            let body = std::mem::take(&mut detail.body);
            detail.body_too_large_bytes = Some(body.len() as i64);
            detail.body_sha256 = Some(body_sha256(&body));
            detail.max_frame_bytes = limit;
        } else {
            let id = &detail.seed.id;
            return Err(format!(
                "seed {id} does not fit one gateway message of {MAX_MESSAGE_BYTES} bytes even without its body and log; read it on the computer"
            ));
        }
    }
}

fn newest_log_that_fits(
    detail: &mut HomeGatewaySeedDetail,
    log: &[HomeGatewaySeedLogEntry],
) -> std::result::Result<Option<Vec<u8>>, String> {
    let mut best = None;
    let (mut fits, mut too_many) = (0, log.len() + 1);
    while fits < too_many {
        let count = usize::midpoint(fits, too_many - 1);
        detail.log = log[..count].to_vec();
        let frame = frame_of(detail)?;
        if frame.len() <= MAX_MESSAGE_BYTES {
            (best, fits) = (Some(frame), count + 1);
        } else {
            too_many = count;
        }
    }
    Ok(best)
}

fn find_block<'a>(blocks: &'a [Block], id: &str) -> Option<&'a Block> {
    blocks.iter().find_map(|block| match block.id == id {
        true => Some(block),
        false => find_block(&block.kids, id),
    })
}

#[methods]
impl Daemon {
    pub async fn home_gateway_send_garden(
        self: &Arc<Self>,
        conn: &PhoneConn,
        sent: &mut Sent,
    ) -> std::result::Result<(), String> {
        let read = match self.read_garden(&conn.phone.profile_id).await {
            Err(err) if !err.is_undeclared() => return Err(err.to_string()),
            read => read.unwrap_or_default(),
        };
        let shown_since = self.clock.wall() - CLOSED_SEED_SHOWN_FOR;
        let mut seeds = Vec::new();
        for seed in read.seeds() {
            let changed_at = parse_rfc3339(&seed.state_changed_at)
                .unwrap_or_else(|| read.stamp(&seed.id).updated_at);
            if closed(&seed.status) && changed_at <= shown_since {
                continue;
            }
            seeds.push(self.home_gateway_seed(&read, seed, conn.api()).await);
        }
        let ids: Vec<String> = seeds.iter().map(|seed| seed.id.clone()).collect();
        let is_new = |seed: &&HomeGatewaySeed| sent.seeds.get(&seed.id) != Some(seed);
        let changed: Vec<HomeGatewaySeed> = seeds.iter().filter(is_new).cloned().collect();
        if changed.is_empty() && sent.seed_ids.as_ref() == Some(&ids) {
            return Ok(());
        }
        send_packed(conn, &changed).await?;
        conn.send(&HomeGatewayGarden {
            ids: ids.clone(),
            ..HomeGatewayGarden::new()
        })
        .await?;
        sent.seed_ids = Some(ids);
        sent.seeds = HashMap::from_iter(seeds.into_iter().map(|seed| (seed.id.clone(), seed)));
        Ok(())
    }

    pub async fn home_gateway_send_seed_changes(
        &self,
        conn: &PhoneConn,
    ) -> std::result::Result<(), String> {
        for id in conn.take_changed_seeds() {
            let seed = match self.read_seed(&id).await {
                Ok((seed, _)) => seed,
                Err(err) => {
                    let is_gone = matches!(&err, Error::Refused(refused) if refused.refusal() == REFUSAL_NOT_FOUND);
                    if !is_gone {
                        let phone = &conn.phone.id;
                        self.logf(&format!(
                            "Home Gateway: phone {phone} misses a change to seed {id}: {err}"
                        ));
                    }
                    continue;
                }
            };
            if seed.profile_id != conn.phone.profile_id {
                continue;
            }
            conn.send(&HomeGatewaySeedChanged {
                seed_id: id,
                ..HomeGatewaySeedChanged::new()
            })
            .await?;
        }
        Ok(())
    }

    async fn home_gateway_seed(
        self: &Arc<Self>,
        read: &GardenRead,
        seed: &Seed,
        api: i64,
    ) -> HomeGatewaySeed {
        let wire = self
            .seed_without_body(read, seed, read.stamp(&seed.id))
            .await;
        let checks = match &wire.plot_progress {
            Some(progress) => progress
                .checks
                .as_ref()
                .map(|checks| HomeGatewayCheckTally {
                    confirmed: checks.confirmed,
                    total: checks.total,
                }),
            None => {
                let checks = wire.checks.iter().flatten();
                let kept: Vec<&str> = checks
                    .filter(|check| !check.removed)
                    .map(|check| &check.state[..])
                    .collect();
                let confirmed = kept.iter().filter(|state| **state == "confirmed").count();
                (!kept.is_empty()).then_some(HomeGatewayCheckTally {
                    confirmed: confirmed as i64,
                    total: kept.len() as i64,
                })
            }
        };
        HomeGatewaySeed {
            id: wire.id,
            slug: wire.step_slug,
            title: wire.title,
            status: status_of(&wire.status).into(),
            claimed: wire.claimed,
            ready: wire.ready,
            waits_for: blockers(read.seeds(), &seed.id),
            state_changed_at: gateway_time(&wire.state_changed_at),
            reason: wire.reason,
            tender: wire.tender.map(|tender| tender.name),
            plot_id: parent_of(seed).map(Into::into),
            wait: wire.wait.filter(|_| api >= WAIT_API).map(gateway_wait),
            progress: wire.plot_progress.map(|progress| HomeGatewayPlotProgress {
                total: progress.total,
                done: progress.done,
                withered: progress.withered,
                growing: progress.growing,
                parked: progress.parked,
                ready: progress.ready,
                blocked: progress.blocked,
            }),
            checks,
        }
    }

    pub async fn home_gateway_profile_seed(&self, conn: &PhoneConn, id: &str) -> Result<Seed> {
        let (seed, _) = self.read_seed(id).await?;
        if seed.profile_id != conn.phone.profile_id {
            return Err(no_such_seed(id));
        }
        Ok(seed)
    }

    async fn home_gateway_seed_get(
        self: &Arc<Self>,
        conn: &PhoneConn,
        asked: HomeGatewaySeedGet,
    ) -> std::result::Result<(), String> {
        let request = asked.request_id.clone();
        let detail = self.home_gateway_seed_detail(conn, asked).await;
        let frame = detail.map_err(|err| err.to_string()).and_then(detail_frame);
        match frame {
            Ok(frame) => conn.send_frame(&frame).await,
            Err(why) => send_seed_error(conn, request, why).await,
        }
    }

    async fn home_gateway_seed_lookup(
        self: &Arc<Self>,
        conn: &PhoneConn,
        asked: HomeGatewaySeedLookup,
    ) -> std::result::Result<(), String> {
        let mut result = HomeGatewaySeedLookupResult {
            request_id: asked.request_id,
            ..HomeGatewaySeedLookupResult::new()
        };
        let profile = &conn.phone.profile_id;
        match self.look_up_seeds(profile, &asked.ids, &asked.slugs).await {
            Err(err) => result.error = Some(err.to_string()),
            Ok((read, found)) => {
                for seed in found {
                    let seed = self.home_gateway_seed(&read, &seed, conn.api()).await;
                    result.seeds.push(seed);
                }
            }
        }
        conn.send(&result).await
    }

    async fn home_gateway_garden_search(
        self: &Arc<Self>,
        conn: &PhoneConn,
        asked: HomeGatewayGardenSearch,
    ) -> std::result::Result<(), String> {
        let search = asked.search.unwrap_or_default();
        let is = match asked.closed {
            Some(true) => "closed",
            Some(false) => "open",
            None => "any",
        };
        let sought = GardenSearchMessage {
            terms: Some(search.split_whitespace().map(str::to_owned).collect()),
            is: Some(vec![is.into()]),
            worker_of: asked.worker_of,
            ids: Some(asked.ids).filter(|ids| !ids.is_empty()),
            bed_id: asked.bed_id,
            no_bed: asked.no_bed,
            plot_id: asked.plot_id,
            no_plot: asked.no_plot,
            tender_id: asked.tender_id,
            no_tender: asked.no_tender,
            limit: asked.first,
            after: asked.after,
            ..GardenSearchMessage::new()
        };
        let found = self.garden_search(&conn.phone.profile_id, &sought).await;
        let error = found.as_ref().err().map(Error::to_string);
        let found = found.unwrap_or_default();
        let seeds = found.hits.into_iter().map(|hit| HomeGatewayFoundSeed {
            part_of: plot_of(&hit.seed.edges),
            closed_at: [STATUS_HARVESTED, STATUS_WITHERED]
                .contains(&&*hit.seed.status)
                .then_some(hit.seed.state_changed_at),
            id: hit.seed.id,
            title: hit.seed.title,
            step_slug: hit.seed.step_slug,
            status: status_of(&hit.seed.status).into(),
            bed_id: hit.seed.bed_id,
            pulse: hit.seed.pulse,
            agent: hit.seed.last_execution_id.map(SessionID::into_inner),
            reason: hit.seed.reason,
            created_at: hit.seed.created_at,
        });
        conn.send(&HomeGatewayGardenSearchResult {
            request_id: asked.request_id,
            seeds: seeds.collect(),
            total: found.total,
            error,
            ..HomeGatewayGardenSearchResult::new()
        })
        .await
    }

    async fn home_gateway_seed_detail(
        self: &Arc<Self>,
        conn: &PhoneConn,
        asked: HomeGatewaySeedGet,
    ) -> Result<HomeGatewaySeedDetail> {
        let seed = self.home_gateway_profile_seed(conn, &asked.seed_id).await?;
        let read = self.read_garden(&seed.profile_id).await?;
        let (notes, log_total) = self.read_notes(&seed.id, "", DOC_MAX_LIMIT).await?;
        let mut detail = HomeGatewaySeedDetail {
            request_id: asked.request_id,
            seed: self.home_gateway_seed(&read, &seed, conn.api()).await,
            log_total,
            ..HomeGatewaySeedDetail::new()
        };
        if conn.api() < ATTN_DOC_API {
            detail.body = self.read_seed_body(&seed.id).await?;
        } else {
            let body = self.read_seed_body_doc(&seed.id).await?;
            if body.doc.is_some() || self.on(&ATTN_DOCS_ENABLED) {
                let json = doc_json(&body)?;
                detail.body_doc_sha256 = Some(body_sha256(&json));
                detail.body_doc_json = Some(json);
            } else {
                detail.body = body.text;
            }
        }
        let checks = read.checks(&seed.id).into_iter().flatten();
        let kept = checks.filter(|check| !check.removed);
        detail.checks = kept
            .map(|check| HomeGatewaySeedCheck {
                state: check_state_of(&check.state).into(),
                id: check.id,
                text: check.text,
                from: check.from,
            })
            .collect();
        for child in read.plot_children(&seed.id) {
            let child = self.home_gateway_seed(&read, &child, conn.api()).await;
            detail.children.push(child);
        }
        let log = notes.into_iter().map(|note| HomeGatewaySeedLogEntry {
            id: note.id,
            kind: note.kind,
            body: note.body,
            author: note.author.name,
            created_at: gateway_time(&note.created_at),
        });
        detail.log = log.collect();
        Ok(detail)
    }

    async fn home_gateway_seed_body_get(
        &self,
        conn: &PhoneConn,
        asked: HomeGatewaySeedBodyGet,
    ) -> std::result::Result<(), String> {
        let request_id = asked.request_id;
        let format = asked.format.filter(|format| !format.is_empty());
        let format = format.unwrap_or_else(|| HOME_GATEWAY_SEED_BODY_FORMAT_MARKDOWN.into());
        let read = async {
            let seed = self
                .home_gateway_profile_seed(conn, asked.seed_id.trim())
                .await?;
            let body = match &format[..] {
                HOME_GATEWAY_SEED_BODY_FORMAT_MARKDOWN => self.read_seed_body(&seed.id).await?,
                HOME_GATEWAY_SEED_BODY_FORMAT_ATTNDOC => {
                    doc_json(&self.read_seed_body_doc(&seed.id).await?)?
                }
                _ => {
                    let format = quote(&format);
                    return Err(Error::Other(format!(
                        "unsupported seed body format {format}"
                    )));
                }
            };
            Ok((seed.id, body))
        };
        let (seed_id, body) = match read.await {
            Ok(read) => read,
            Err(err) => return send_seed_error(conn, request_id, err.to_string()).await,
        };
        let (digest, size) = (body_sha256(&body), body.len());
        if asked.body_sha256.is_some_and(|known| known != digest) {
            return conn
                .send(&HomeGatewaySeedBodyMismatch {
                    request_id,
                    seed_id,
                    body_sha256: digest,
                    size: size as i64,
                    ..HomeGatewaySeedBodyMismatch::new()
                })
                .await;
        }
        let offset = asked.offset;
        let Some(from) = usize::try_from(offset).ok().filter(|from| *from <= size) else {
            let why = format!(
                "offset {offset} is outside seed {seed_id}'s body, which holds {size} bytes"
            );
            return send_seed_error(conn, request_id, why).await;
        };
        let chunk = &body.as_bytes()[from..size.min(from + IMAGE_CHUNK_BYTES)];
        conn.send(&HomeGatewaySeedBodyChunk {
            request_id,
            seed_id,
            offset,
            size: size as i64,
            body_sha256: digest,
            data_base64: BASE64_STANDARD.encode(chunk),
            ..HomeGatewaySeedBodyChunk::new()
        })
        .await
    }

    /// Checks or clears an item of a seed's body, and answers with the stamp of the body after it.
    async fn home_gateway_toggle_seed_block(
        self: &Arc<Self>,
        conn: &PhoneConn,
        asked: HomeGatewaySeedBlockToggle,
    ) -> Result<String> {
        let seed = self
            .home_gateway_profile_seed(conn, asked.seed_id.trim())
            .await?;
        let (block, expected) = (asked.block_id.trim(), asked.body_doc_sha256.trim());
        if block.is_empty() {
            return refuse(
                REFUSAL_INVALID_INPUT,
                "block_id is required to toggle a checklist item",
            );
        }
        if expected.is_empty() {
            return refuse(
                REFUSAL_INVALID_INPUT,
                "body_doc_sha256 is required to toggle a checklist item",
            );
        }
        let id = &seed.id;
        let current = self.read_seed_body_doc(id).await?;
        let json = doc_json(&current)?;
        if body_sha256(&json) != expected {
            return refuse(
                REFUSAL_CONFLICT,
                format!("{id}'s body changed; refresh before toggling {block}"),
            );
        }
        let doc = parse_strict(&json).map_err(Error::Other)?;
        let Some(target) = find_block(&doc.blocks, block) else {
            return refuse(
                REFUSAL_NOT_FOUND,
                format!("block {block} does not exist in {id}"),
            );
        };
        if target.t != "todo" {
            let kind = &target.t;
            return refuse(
                REFUSAL_INVALID_INPUT,
                format!("block {block} in {id} is {kind}, not a checklist item"),
            );
        }
        let check = BlockOp::SetAttr {
            block_id: block.into(),
            key: "checked".into(),
            value: Some(Value::Bool(asked.checked)),
        };
        let applied = apply_ops(&doc, &[check]);
        let (next, ops) = applied.map_err(|err| Error::Other(err.to_string()))?;
        let canonical = marshal_canonical(&next).map_err(Error::Other)?;
        let stamp = body_sha256(&canonical);
        let made_on = seed_backing_hash(&current);
        let by = Some(&conn.caller);
        self.commit_inline_body_edit(id, next.clone(), canonical, &made_on, by)
            .await?;
        let author = Author {
            kind: AuthorKind::User,
            ..Author::default()
        };
        let by = (author, String::new());
        self.sync_open_seed_block_doc(&seed.profile_id, id, &made_on, ops, next, by)
            .await;
        Ok(stamp)
    }

    async fn home_gateway_note_seed(&self, conn: &PhoneConn, id: &str, body: &str) -> Result<()> {
        self.home_gateway_profile_seed(conn, id).await?;
        let note = NewNote {
            body,
            kind: "",
            document: None,
            attention_requested: false,
            cause: SessionID::default(),
        };
        self.append_seed_note(id, Some(conn.caller.clone()), note)
            .await?;
        Ok(())
    }

    async fn home_gateway_move_seed(
        self: &Arc<Self>,
        conn: &PhoneConn,
        asked: &HomeGatewaySeedMove,
    ) -> Result<()> {
        let verb = match &asked.verb[..] {
            HOME_GATEWAY_SEED_VERB_PARK => Verb::Park,
            HOME_GATEWAY_SEED_VERB_HARVEST => Verb::Harvest,
            HOME_GATEWAY_SEED_VERB_WITHER => Verb::Wither,
            HOME_GATEWAY_SEED_VERB_REPLANT => Verb::Replant,
            verb => {
                let verb = quote(verb);
                return refuse(
                    REFUSAL_INVALID_INPUT,
                    format!(
                        "{verb} is not a move the phone makes; it parks, harvests, withers or replants"
                    ),
                );
            }
        };
        let (id, text) = (&asked.seed_id[..], &asked.text[..]);
        self.home_gateway_profile_seed(conn, id).await?;
        let mut ask = Ask {
            actor: Some(conn.caller.clone()),
            force: true,
            ..Ask::default()
        };
        let mut comment = "";
        match verb {
            Verb::Harvest | Verb::Wither => ask.reason = text.into(),
            Verb::Park => comment = text,
            Verb::Replant if !text.is_empty() => {
                self.home_gateway_note_seed(conn, id, text).await?;
            }
            _ => {}
        }
        self.move_seed(MoveAsked {
            id,
            verb,
            ask,
            comment,
            expected: None,
        })
        .await?;
        Ok(())
    }

    async fn home_gateway_end_seed_wait(
        self: &Arc<Self>,
        conn: &PhoneConn,
        asked: &HomeGatewaySeedWaitEndCommand,
    ) -> Result<()> {
        let id = &asked.seed_id;
        self.home_gateway_profile_seed(conn, id).await?;
        match &asked.action[..] {
            HOME_GATEWAY_SEED_WAIT_ACTION_WAKE_NOW => {
                self.wake_seed_wait_now(id, Some(&conn.caller)).await?;
            }
            HOME_GATEWAY_SEED_WAIT_ACTION_CANCEL => {
                let clear = WaitAsked {
                    seed: id.clone(),
                    clear: true,
                    ..WaitAsked::default()
                };
                self.seed_wait(clear, Some(&conn.caller)).await?;
            }
            action => {
                let action = quote(action);
                return refuse(
                    REFUSAL_INVALID_INPUT,
                    format!("{action} is not a way the phone ends a wait; it wakes now or cancels"),
                );
            }
        }
        Ok(())
    }
}
