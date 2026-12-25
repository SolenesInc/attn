//! What the garden serves, tells and does at the start.

use std::sync::Arc;
use std::time::Duration;

use attn_foundation::setting::GARDEN_TENDER_RESUME;
use attn_garden::garden::{
    beds_schema, body_versions_schema, dispatches_schema, notes_schema, seed_bodies_schema,
    seeds_schema,
};
use attn_machine::jobs::HandlerConfig;
use attn_protocol::{
    GardenBedDeleteMessage, GardenBedDeleteResultMessage, GardenBedSaveMessage,
    GardenBedSaveResultMessage, SeedBedSetMessage, SeedBedSetResultMessage,
    SeedFileTransferHereMessage, SeedTransitionMessage,
};
use attn_rt::bus::Gap;
use attn_rt::docstore::{CHANGED, COLLECTION_REDECLARED, COLLECTION_REMOVED};
use attn_rt::golang::quote;
use attn_rt::receive::{
    Beside, Holds, Recovery, Refusal, Rules, Scope, Way, everyone, within_profile,
};
use serde_json::{Map, json};

use super::harvest_when::harvest_when_requested;
use super::push::{is_beds_fact, is_garden_setting, is_seeds_fact};
use super::roles::{SEED_BELL_CONSUMER, SEED_EVENTS};
use super::unconverted::UNCONVERTED;
use super::wait_moves::SEED_WAIT_VIEW_CHANGED;
use crate::daemon::facts::SESSION_RESPAWNED;
use crate::daemon::websocket::WsClient;
use crate::daemon::{Daemon, Features, FirstPart, Runs, Step};

const CONVERSATION_KEPT_CHANGED: &str = "conversation.kept.changed";
const SEED_AUTHORIZATION_TYPED: &str = "seed_authorization.typed";
const SETTING_CHANGED: &str = "setting.changed";
const WAKE_CHECK_FACTS: [&str; 4] = [
    "outpost.changed",
    "worktree.created",
    "worktree.deleted",
    "crew.updated",
];

const DEADLINE_KIND: &str = "seed_wait_deadline";
// Go's own numbers, unmeasured there too.
const DEADLINE_TICK: Duration = Duration::from_secs(60);
const DEADLINE_TIMEOUT: Duration = Duration::from_secs(120);

pub fn register(f: &mut Features) {
    f.left_out(&UNCONVERTED);
    catalog(f);
    socket(f);
    app(f);
    projections(f);
    f.commands.machine(
        false,
        |d: Arc<Daemon>, _, m: SeedFileTransferHereMessage| async move {
            Ok(d.transfer_seed_file_here(m).await?)
        },
    );
    f.setting_check(&GARDEN_TENDER_RESUME, |_, _, value| async move {
        match &value.trim().to_lowercase()[..] {
            "" | "on" | "off" => Ok(()),
            _ => Err(format!(
                "garden.tender_resume is on or off, not {}",
                quote(&value)
            )),
        }
    });
    f.first_screen_of_client(first_garden);
    f.home_reset(|d| d.garden.untracked_harvests.lock().clear());
    f.consumer(
        SEED_BELL_CONSUMER,
        [SEED_EVENTS],
        |_, _, gap| async move { gap.map_or(Ok(()), incomplete_history) },
        |d, _, event| async move {
            let rung = d.handle_garden_seed_event(&event).await;
            rung.map_err(|err| err.to_string())
        },
    );
    f.cron(
        DEADLINE_KIND,
        Runs::AtHome,
        |_| Some(DEADLINE_TICK),
        HandlerConfig {
            timeout: DEADLINE_TIMEOUT,
            ..HandlerConfig::default()
        },
        |d, _, _| async move {
            d.post_due_seed_wait_deadlines(d.clock.now()).await;
            Ok(String::new())
        },
    );
    f.step(Step::EnsureGardenCollections, |d, _| async move {
        d.ensure_garden_collections().await;
        Ok(())
    });
    f.step(Step::AdoptInlineSeedBodies, |d, _| async move {
        let adopted = d.adopt_inline_seed_bodies().await;
        adopted.map_err(|err| format!("keep seed bodies from an older build: {err}"))
    });
    f.step(Step::ReconcileSeedFileObservations, |d, _| async move {
        let held = d.clock.hold();
        let running = d.clone();
        d.life.go("reconcileSeedFileObservations", async move {
            let _held = held;
            if let Err(err) = running.reconcile_seed_file_observations().await {
                running.logf(&format!(
                    "Garden seed file startup reconciliation incomplete: {err}"
                ));
            }
        });
        Ok(())
    });
}

fn catalog(f: &mut Features) {
    f.catalog("presence", Daemon::presence_command);
    f.catalog("seed attach", Daemon::seed_attach_command);
    f.catalog("seed authorization", Daemon::seed_authorization_command);
    f.catalog("seed detach", Daemon::seed_detach_command);
    f.catalog("seed edit", Daemon::seed_edit_command);
    f.catalog("seed export", Daemon::seed_export_command);
    f.catalog("seed guide", Daemon::seed_guide_command);
    f.catalog("seed harvest", Daemon::seed_harvest_command);
    f.catalog("seed link", Daemon::seed_link_command);
    f.catalog("seed ls", Daemon::seed_ls_command);
    f.catalog("seed note", Daemon::seed_note_command);
    f.catalog("seed notes", Daemon::seed_notes_command);
    f.catalog("seed park", Daemon::seed_park_command);
    f.catalog("seed patch", Daemon::seed_patch_command);
    f.catalog("seed plant", Daemon::seed_plant_command);
    f.catalog("seed plot", Daemon::seed_plot_command);
    f.catalog("seed prime", Daemon::seed_prime_command);
    f.catalog("seed pulse", Daemon::seed_pulse_command);
    f.catalog("seed ready", Daemon::seed_ready_command);
    f.catalog("seed replant", Daemon::seed_replant_command);
    f.catalog("seed rollback", Daemon::seed_rollback_command);
    f.catalog("seed search", Daemon::seed_search_command);
    f.catalog("seed send-to-chief", Daemon::seed_send_to_chief_command);
    f.catalog("seed show", Daemon::seed_show_command);
    f.catalog("seed tend", Daemon::seed_tend_command);
    f.catalog("seed unlink", Daemon::seed_unlink_command);
    f.catalog("seed unwatch", Daemon::seed_unwatch_command);
    f.catalog("seed wait", Daemon::seed_wait_command);
    f.catalog("seed watch", Daemon::seed_watch_command);
    f.catalog("seed wither", Daemon::seed_wither_command);
    f.catalog("seed bed add", Daemon::seed_bed_add_command);
    f.catalog("seed bed assign", Daemon::seed_bed_assign_command);
    f.catalog("seed bed ls", Daemon::seed_bed_ls_command);
    f.catalog("seed bed rm", Daemon::seed_bed_rm_command);
    f.catalog("seed bed set", Daemon::seed_bed_set_command);
    f.catalog("seed check add", Daemon::seed_check_add_command);
    f.catalog("seed check confirm", Daemon::seed_check_confirm_command);
    f.catalog("seed check edit", Daemon::seed_check_edit_command);
    f.catalog("seed check reject", Daemon::seed_check_reject_command);
    f.catalog("seed check remove", Daemon::seed_check_remove_command);
    f.catalog("seed check reopen", Daemon::seed_check_reopen_command);
    f.catalog("seed check report", Daemon::seed_check_report_command);
    f.catalog("seed check restore", Daemon::seed_check_restore_command);
    f.catalog("seed check uncheck", Daemon::seed_check_uncheck_command);
}

fn scoped<M>() -> Scope<Daemon, M> {
    everyone("the handler finds the profile of the caller and of the seed")
}

fn socket(f: &mut Features) {
    let served = Recovery::Served;
    let commands = &mut f.commands;
    commands.socket_conn(Daemon::seed_file_transfer_from_socket, scoped(), served);
    commands.socket(Daemon::seed_authorization_from_socket, scoped(), served);
    commands.socket(Daemon::seed_transition_from_socket, scoped(), served);
    commands.socket(Daemon::seed_note_from_socket, scoped(), served);
    commands.socket_conn(Daemon::seed_check_from_socket, scoped(), served);
    commands.socket(Daemon::seed_send_to_chief_from_socket, scoped(), served);
}

fn app(f: &mut Features) {
    macro_rules! serve {
        ($handler:ident, $way:ident) => {
            f.commands.app(
                Daemon::$handler,
                $way,
                scoped(),
                Recovery::Served,
                Rules::default(),
            )
        };
    }
    f.commands.app(
        Daemon::seed_transition_from_app,
        |d: &Daemon, m: &SeedTransitionMessage| {
            let session = m.source_session_id.as_deref().unwrap_or_default().trim();
            match harvest_when_requested(m) && !d.session_host(session).is_empty() {
                true => Way::InOrderBeside(d.session_order(session)),
                false => Way::Holds,
            }
        },
        scoped(),
        Recovery::Served,
        Rules::default(),
    );
    serve!(seed_file_transfer_from_app, Beside);
    serve!(seed_resume_from_app, Beside);
    serve!(seed_send_to_chief_from_app, Beside);
    serve!(seed_note_from_app, Holds);
    serve!(seed_authorization_from_app, Holds);
    serve!(seed_check_from_app, Holds);
    serve!(seed_wait_end_from_app, Beside);
    serve!(seed_document_get, Holds);
    serve!(garden_seeds_page_get, Beside);
    serve!(garden_search_get, Beside);
    serve!(garden_seeds_lookup, Beside);
    f.commands.app(
        Daemon::garden_bed_save,
        Beside,
        within_profile(|d: &Daemon, profile, m: &GardenBedSaveMessage| {
            Box::pin(d.require_bed_in_profile(profile, m.id.as_deref().unwrap_or_default()))
        }),
        Recovery::Served,
        Rules {
            refuses: Some(refuse_bed_save),
            ..Rules::default()
        },
    );
    f.commands.app(
        Daemon::garden_bed_delete,
        Holds,
        within_profile(|d: &Daemon, profile, m: &GardenBedDeleteMessage| {
            Box::pin(d.require_bed_in_profile(profile, &m.id))
        }),
        Recovery::Served,
        Rules {
            refuses: Some(refuse_bed_delete),
            ..Rules::default()
        },
    );
    f.commands.app(
        Daemon::seed_bed_set_from_app,
        Holds,
        within_profile(|d: &Daemon, profile, m: &SeedBedSetMessage| {
            Box::pin(d.require_bed_in_profile(profile, m.bed_id.as_deref().unwrap_or_default()))
        }),
        Recovery::Served,
        Rules {
            refuses: Some(refuse_seed_bed_set),
            ..Rules::default()
        },
    );
}

fn refuse_bed_save(
    d: &Daemon,
    client: &Arc<WsClient>,
    m: &GardenBedSaveMessage,
    refusal: &Refusal,
) {
    let refused = GardenBedSaveResultMessage {
        event: "garden_bed_save_result".into(),
        request_id: m.request_id.clone(),
        error: Some(refusal.reason().into()),
        ..Default::default()
    };
    d.send_to_client(client, &refused);
}

fn refuse_bed_delete(
    d: &Daemon,
    client: &Arc<WsClient>,
    m: &GardenBedDeleteMessage,
    refusal: &Refusal,
) {
    let refused = GardenBedDeleteResultMessage {
        event: "garden_bed_delete_result".into(),
        request_id: m.request_id.clone(),
        error: Some(refusal.reason().into()),
        ..Default::default()
    };
    d.send_to_client(client, &refused);
}

fn refuse_seed_bed_set(
    d: &Daemon,
    client: &Arc<WsClient>,
    m: &SeedBedSetMessage,
    refusal: &Refusal,
) {
    let refused = SeedBedSetResultMessage {
        event: "seed_bed_set_result".into(),
        request_id: m.request_id.clone(),
        error: Some(refusal.reason().into()),
        ..Default::default()
    };
    d.send_to_client(client, &refused);
}

fn projections(f: &mut Features) {
    let rules = &mut f.projections;
    rules.on(WAKE_CHECK_FACTS, |d, _| async move {
        d.project_wake_checks().await
    });
    rules.on([SETTING_CHANGED], |d, event| async move {
        if event.subject == GARDEN_TENDER_RESUME.key {
            d.project_wake_checks().await;
        }
        if is_garden_setting(&event.subject) {
            d.project_garden_beds().await;
            d.project_garden_seeds().await;
        }
    });
    let seeds_shown = [
        SESSION_RESPAWNED,
        CONVERSATION_KEPT_CHANGED,
        SEED_AUTHORIZATION_TYPED,
    ];
    rules.on(
        seeds_shown,
        |d, _| async move { d.project_garden_seeds().await },
    );
    rules.on(
        [CHANGED, COLLECTION_REMOVED, COLLECTION_REDECLARED],
        |d, event| async move {
            if is_seeds_fact(&event.subject) {
                d.project_garden_seeds().await;
            }
            if is_beds_fact(&event.subject) {
                d.project_garden_beds().await;
                d.project_garden_seeds().await;
            }
        },
    );
    rules.on([SEED_EVENTS], |d, _| async move {
        d.project_garden_unchanged().await
    });
    rules.on([SEED_WAIT_VIEW_CHANGED], |d, event| async move {
        d.project_wait_view_changed(&event.subject).await
    });
}

fn incomplete_history(gap: Gap) -> Result<(), String> {
    Err(format!(
        "garden seed event history is incomplete: consumer cursor={}, earliest={}, head={}, missed={}",
        gap.cursor, gap.earliest, gap.head, gap.missed
    ))
}

async fn first_garden(d: Arc<Daemon>, client: Arc<WsClient>) -> Result<FirstPart, String> {
    let garden = d.first_garden(&client).await;
    let beds = d.beds_shown(&client.selected_profile()).await;
    let mut fields = Map::from_iter([
        ("seeds".to_string(), json!(garden.seeds)),
        ("seeds_total".to_string(), json!(garden.total)),
        ("garden_beds".to_string(), json!(beds)),
    ]);
    if let Some(counts) = &garden.closed_counts {
        fields.insert("garden_closed_counts".into(), json!(counts));
    }
    Ok(FirstPart {
        fields,
        sent: Some(Box::new(move || garden.sent())),
    })
}

impl Daemon {
    pub async fn ensure_garden_collections(&self) {
        let mut any_redeclared = false;
        for schema in [
            seeds_schema(),
            seed_bodies_schema(),
            notes_schema(),
            body_versions_schema(),
            dispatches_schema(),
            beds_schema(),
        ] {
            let target = schema.target();
            match self.documents.define(schema).await {
                Ok(redeclared) => any_redeclared |= redeclared,
                Err(err) => self.logf(&format!("garden: declaring {target}: {err}")),
            }
        }
        if any_redeclared {
            self.announce_committed().await;
        }
    }
}
