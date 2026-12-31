use std::sync::Arc;

use attn_asks::automation::{
    DeliveryIds, EffectiveLaunch, Snapshot, WorkRequest, parse_pull_request_input,
};
use attn_foundation::command::HandlerError;
use attn_foundation::who::{Actor, Party};
use attn_garden::garden;
use attn_garden::garden::{
    Ask, COLLECTION_SEEDS, Outcome, Seed, Verb, closed, step_slug, trim_reason, validate_plant,
};
use attn_git::disk;
use attn_protocol::SessionID;
use attn_protocol::go_values::{STATUS_GROWING, STATUS_HARVESTED, STATUS_PLANTED};
use attn_rt::files;
use attn_rt::golang::filepath;
use attn_rt::golang::text::PathError;
use attn_store::AutomationRun;
use attn_transcript::prompts::render_text;

use crate::automations_deliver::context_of;
use crate::prelude::*;
use attnd_base::crew::failed;
use attnd_base::garden::notes::NewNote;
use attnd_base::garden::transitions::MoveAsked;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

/// The seed of a run, ready for its agent.
pub struct AutomationSeed {
    /// It had an earlier run of the automation already.
    pub continues: bool,
    /// How it was closed, when it was opened again for this run.
    pub was_closed: Option<SeedClose>,
}

pub struct SeedClose {
    verb: Verb,
    reason: String,
}

/// What a run on a pull request calls its session and its seed.
pub(super) struct ReviewNames {
    pub session: String,
    pub seed: String,
}

pub(super) fn review_names(request: &WorkRequest) -> Option<ReviewNames> {
    let input = parse_pull_request_input(context_of(request)).ok()?;
    let mut session = format!("{}#{}", input.repository, input.number);
    let model = request.launch.model.trim();
    if !model.is_empty() {
        session = format!("{session} · {model}");
    }
    let seed = format!("Review {session}");
    Some(ReviewNames { session, seed })
}

/// A move that the session itself asks for and that tells nobody.
fn quiet_ask(session: &SessionID, reason: &str) -> Ask {
    let party = Party::session(session.as_str());
    Ask {
        actor: Some(party.clone().actor()),
        claimant: Some(party),
        reason: reason.into(),
        suppress_notification: true,
        ..Ask::default()
    }
}

fn moved<'a>(id: &'a str, verb: Verb, ask: Ask) -> MoveAsked<'a> {
    MoveAsked {
        id,
        verb,
        ask,
        comment: "",
        expected: None,
    }
}

#[methods]
impl Daemon {
    pub(super) async fn session_or_attn(&self, session: &str) -> Actor {
        match session.trim() {
            "" => Actor::ATTN,
            session => self.party_of_session(session).await.actor(),
        }
    }

    /// Writes on the seed of a run how the run ended. A seed that was the run's alone withers.
    pub(super) async fn record_automation_outcome(
        self: &Arc<Self>,
        run: &AutomationRun,
        comment: &str,
    ) -> Result<(), HandlerError> {
        let seed_id = &run.seed_id;
        if seed_id.trim().is_empty() {
            return Ok(());
        }
        let continues = self.automation_run_continues(run.definition_id, seed_id, &run.id);
        let continues = continues.await;
        let continues =
            continues.map_err(|err| failed("record automation outcome: load continuity", err))?;
        if self.read_seed(seed_id).await.is_err() {
            let ensured = self
                .ensure_automation_seed(&request_of_ended_run(run))
                .await;
            ensured.map_err(|err| failed("record automation outcome: ensure seed", err))?;
        }
        let (seed, _) = self.read_seed(seed_id).await?;
        if closed(&seed.status) && seed.reason == trim_reason(comment) {
            return Ok(());
        }
        let withers = !continues && !closed(&seed.status);
        if !withers || trim_reason(comment) != comment.trim() {
            self.note_automation_outcome(run, comment, continues)
                .await?;
        }
        if withers {
            let ask = Ask {
                actor: Some(Party::session(run.session_id.as_str()).actor()),
                reason: trim_reason(comment),
                ..Ask::default()
            };
            self.move_seed(moved(seed_id, Verb::Wither, ask)).await?;
        }
        Ok(())
    }

    async fn note_automation_outcome(
        &self,
        run: &AutomationRun,
        comment: &str,
        continues: bool,
    ) -> Result<(), HandlerError> {
        let notes = self.read_every_note(&run.seed_id).await;
        let notes =
            notes.map_err(|err| failed("record automation outcome: read notes", err.into()))?;
        if notes.iter().any(|note| note.body == comment) {
            return Ok(());
        }
        let note = NewNote {
            body: comment,
            kind: "",
            document: None,
            attention_requested: true,
            cause: match continues {
                true => SessionID::default(),
                false => run.session_id.clone(),
            },
        };
        let author = self.session_or_attn(run.session_id.as_str()).await;
        let noted = self
            .append_seed_note(&run.seed_id, Some(author), note)
            .await;
        noted.map_err(|err| failed("record automation outcome: append note", err.into()))?;
        Ok(())
    }

    pub(super) async fn ensure_automation_seed(
        self: &Arc<Self>,
        request: &WorkRequest,
    ) -> Result<AutomationSeed, HandlerError> {
        let definition = self
            .store
            .for_profile(&request.ids.profile_id)
            .automation_definition_including_deleted(request.definition_id)
            .await?
            .ok_or("definition missing")?;
        let ids = &request.ids;
        if ids.seed_id.is_empty() {
            return Err("automation seed id missing".into());
        }
        if !request.continuity_key.is_empty() {
            let binding = self.store.active_automation_continuity_binding(
                request.definition_id,
                &request.continuity_key,
            );
            let binding = binding.await?.filter(|binding| {
                binding.seed_id == ids.seed_id && binding.session_id.as_str() == ids.session_id
            });
            binding.ok_or("automation seed does not match its continuity binding")?;
        }
        let continues =
            self.automation_run_continues(request.definition_id, &ids.seed_id, &request.run_id);
        let continues = continues.await?;
        let was_closed = match self.read_seed(&ids.seed_id).await {
            Ok((seed, _)) => self.take_automation_seed(request, seed, continues).await?,
            Err(_) => {
                let title = match review_names(request) {
                    Some(names) => names.seed,
                    None => definition.name,
                };
                self.plant_automation_seed(request, title.trim()).await?;
                None
            }
        };
        if let Some(bound) = self.dispatch_crown(&ids.session_id).await
            && bound != ids.seed_id
        {
            let why = format!(
                "automation session is bound to {bound}, want {}",
                ids.seed_id
            );
            return Err(why.into());
        }
        Ok(AutomationSeed {
            continues,
            was_closed,
        })
    }

    async fn take_automation_seed(
        self: &Arc<Self>,
        request: &WorkRequest,
        seed: Seed,
        continues: bool,
    ) -> Result<Option<SeedClose>, HandlerError> {
        let session = SessionID::new(&request.ids.session_id);
        self.require_seed_in_profile(&seed.id, &request.ids.profile_id, false)
            .await?;
        if continues {
            let watched = self.set_seed_watch(&session, &seed.id, true).await;
            watched.map_err(|err| {
                let what = format!("watch automation continuation seed {}", seed.id);
                failed(&what, err.into())
            })?;
        }
        if seed.tender == Some(Party::session(session.as_str())) && seed.status == STATUS_GROWING {
            return Ok(None);
        }
        self.activate_automation_seed(request.definition_id, &seed.id, &session)
            .await
    }

    async fn plant_automation_seed(
        &self,
        request: &WorkRequest,
        title: &str,
    ) -> Result<(), HandlerError> {
        let body = request.prompt.trim();
        validate_plant(title, body)?;
        if self.garden_collection(COLLECTION_SEEDS).await.is_err() {
            self.ensure_garden_collections().await;
            self.garden_collection(COLLECTION_SEEDS).await?;
        }
        let ids = &request.ids;
        let mut seed = Seed {
            profile_id: ids.profile_id.clone(),
            id: ids.seed_id.clone(),
            title: title.into(),
            status: STATUS_PLANTED.into(),
            step_slug: step_slug(title),
            planter: Some(Actor::ATTN),
            automation_id: request.definition_id,
            ..Seed::default()
        };
        self.initialize_seed_lifecycle(&mut seed);
        let session = Party::session(&ids.session_id[..]);
        let tend = Ask {
            actor: Some(session.clone().actor()),
            claimant: Some(session),
            ..Ask::default()
        };
        let standing = self.standing_on(&seed, tend.actor.as_ref(), true).await;
        if let Outcome::Moved { seed: tended, .. } =
            garden::transition(&seed, Verb::Tend, &tend, &standing, &[])?
        {
            seed = *tended;
        }
        seed.last_execution_id = SessionID::new(&ids.session_id);
        self.plant_seeds(&mut [seed], &[body.into()]).await?;
        Ok(())
    }

    /// Gives the seed of an earlier run to the session of this one.
    async fn activate_automation_seed(
        self: &Arc<Self>,
        definition: i64,
        id: &str,
        session: &SessionID,
    ) -> Result<Option<SeedClose>, HandlerError> {
        let doing = |what: &str| format!("{what} automation continuation seed {id}");
        let read = self.read_seed(id).await;
        let (mut seed, _) = read.map_err(|err| failed(&doing("read"), err.into()))?;
        let mut was_closed = None;
        if closed(&seed.status) {
            was_closed = Some(SeedClose {
                verb: match seed.status == STATUS_HARVESTED {
                    true => Verb::Harvest,
                    false => Verb::Wither,
                },
                reason: seed.reason.clone(),
            });
            let replanted = self.move_seed(moved(id, Verb::Replant, quiet_ask(session, "")));
            let replanted = replanted.await;
            replanted.map_err(|err| failed(&doing("replant"), err.into()))?;
            seed.status = STATUS_PLANTED.into();
        }
        let claimant = Party::session(session.as_str());
        if seed.status == STATUS_GROWING && seed.tender.as_ref() == Some(&claimant) {
            return Ok(was_closed);
        }
        let mut tend = quiet_ask(session, "");
        let previous = seed.tender.as_ref().and_then(Party::as_session);
        if let Some(previous) = previous.filter(|&previous| previous != session.as_str())
            && self.parties_now().await.claim_holds(&seed)
        {
            let previous = SessionID::new(previous);
            let handed_over = self
                .store
                .automation_session_awaits_rotated_seed(definition, id, session, &previous);
            if handed_over.await? {
                tend = Ask {
                    force: true,
                    suppress_notification: false,
                    ..tend
                };
            }
        }
        let tended = self.move_seed(moved(id, Verb::Tend, tend)).await;
        tended.map_err(|err| failed(&doing("tend"), err.into()))?;
        Ok(was_closed)
    }

    pub(super) async fn close_automation_seed_again(
        self: &Arc<Self>,
        request: &WorkRequest,
        close: SeedClose,
    ) -> Result<(), HandlerError> {
        let ask = quiet_ask(&SessionID::new(&request.ids.session_id), &close.reason);
        self.move_seed(moved(&request.ids.seed_id, close.verb, ask))
            .await?;
        Ok(())
    }

    /// Tells the seed of the earlier runs about this one, once.
    pub(super) async fn note_automation_occurrence(
        &self,
        request: &WorkRequest,
    ) -> Result<(), HandlerError> {
        let input = self.automation_occurrence_input(request).await?;
        let (_, queue) = self.automation_definition_now(request.definition_id).await;
        let ids = &request.ids;
        let tools = self.session_carries_agent_tools(&ids.session_id).await;
        let body = render_text(
            "automation",
            "occurrence-note",
            &[
                ("run_id", &request.run_id),
                ("input_path", &input),
                ("automations_queue", &queue.to_string()),
                ("agent_tools", &tools.to_string()),
            ],
        );
        let accepted = body.split('\n').next().unwrap_or_default();
        let notes = self.read_every_note(&ids.seed_id).await?;
        if notes.iter().any(|note| note.body.starts_with(accepted)) {
            return Ok(());
        }
        let note = NewNote {
            body: &body,
            kind: "",
            document: None,
            attention_requested: false,
            cause: SessionID::new(&ids.session_id),
        };
        let author = self.session_or_attn(&ids.session_id).await;
        self.append_seed_note(&ids.seed_id, Some(author), note)
            .await?;
        Ok(())
    }

    pub(super) fn automation_occurrence_path(&self, run: &str) -> String {
        let root = self.data_root.to_string_lossy();
        filepath::join(&[&root, "automation", "occurrences", &format!("{run}.json")])
    }

    /// The file that tells the agent of a run why it runs.
    pub(super) async fn automation_occurrence_input(
        &self,
        request: &WorkRequest,
    ) -> Result<String, HandlerError> {
        let run = &request.run_id;
        if filepath::base(run) != run || run.trim().is_empty() {
            return Err("invalid automation run id".into());
        }
        let path = self.automation_occurrence_path(run);
        let (written, prefix) = (path.clone(), format!("{run}-"));
        let context = context_of(request).to_string();
        files::run(move |fs| -> Result<(), HandlerError> {
            let dir = filepath::dir(&written);
            fs.create_dir_all(&dir, 0o700).map_err(|err| {
                failed(
                    "create automation occurrence directory",
                    PathError::new("mkdir", &dir, err).into(),
                )
            })?;
            match fs.read(&written) {
                Ok(current) if current == context.as_bytes() => return Ok(()),
                Ok(_) => {
                    return Err(
                        "automation occurrence artifact disagrees with durable payload".into(),
                    );
                }
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
                Err(err) => {
                    return Err(failed(
                        "read automation occurrence artifact",
                        PathError::new("open", &written, err).into(),
                    ));
                }
            }
            let made = fs.create_temp(&dir, &prefix);
            let (mut draft, drafted) = made.map_err(|err| {
                failed(
                    "create automation occurrence artifact",
                    PathError::new("open", &dir, err).into(),
                )
            })?;
            let published = std::io::Write::write_all(&mut draft, context.as_bytes())
                .and_then(|()| files::close(draft))
                .map_err(HandlerError::from)
                .and_then(|()| {
                    let drafted = drafted.to_string_lossy();
                    let renamed = disk::rename(fs, &drafted, &written);
                    renamed
                        .map_err(|err| failed("publish automation occurrence artifact", err.into()))
                });
            if published.is_err() {
                let _ = fs.remove_file(&drafted);
            }
            published
        })
        .await?;
        Ok(path)
    }
}

/// What is known of the work of a run whose seed was never planted.
fn request_of_ended_run(run: &AutomationRun) -> WorkRequest {
    let snapshot = serde_json::from_str::<Snapshot>(&run.snapshot_json);
    let (prompt, agent) = match snapshot {
        Ok(snapshot) => (snapshot.prompt, snapshot.launch.agent),
        Err(_) => ("Automation delivery".into(), String::new()),
    };
    WorkRequest {
        run_id: run.id.clone(),
        definition_id: run.definition_id,
        prompt,
        launch: EffectiveLaunch {
            agent,
            ..EffectiveLaunch::default()
        },
        ids: DeliveryIds {
            seed_id: run.seed_id.clone(),
            session_id: run.session_id.to_string(),
            profile_id: run.profile_id.clone(),
        },
        ..WorkRequest::default()
    }
}
