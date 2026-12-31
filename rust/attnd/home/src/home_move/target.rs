//! The side of the machine that the home moves to: what it stages, commits and forgets when the home asks, and what it
//! tells a machine that takes itself for the home.

use std::io;
use std::io::{BufReader, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use attn_asks::homemove;
use attn_asks::homemove::{Record, Side, Step};
use attn_foundation::{config, crashpoint};
use attn_links::bridge;
use attn_links::bridge::{Conn, Identity, NewChannel, Refusal};
use attn_machine::analytics::{Stream, hash_subject};
use attn_rt::golang::quote;
use attn_rt::{CancelCtx, files, gojson, golang, pausepoint};
use attn_schema::migrations::latest_schema_version;
use attn_store::{
    MIRROR_DB_FILE_NAME, MovedHome, MovedHomeFiles, build_moved_home, forget_secrets_in_keychain,
    keep_moved_secrets,
};

use crate::home_move::archive::{Blocking, line_of, receive_files};
use crate::home_move::checks::CheckRequest;
use crate::home_move::{MoveRequest, Stage, Staged, TARGET_BUSY};
use crate::prelude::*;
use attnd_base::home::home_move::exit_for_move;
use attnd_base::home::home_move::target::{frozen_notebook, keep_frozen_notebook, moved_home_path};
use attnd_base::home::home_move_unit::write_private;
use attnd_base::pausepoints;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

/// The reasons of a refusal, which both machines look for.
pub(super) const MOVED: &str = "moved";

const ROLLED_BACK: &str = "rolled-back";

const HOME: &str = "home";

fn parsed<T: serde::de::DeserializeOwned>(raw: &[u8]) -> Result<T, String> {
    gojson::parse(raw).map_err(|err| err.to_string())
}

/// Refuses the bridge, and ends this daemon once the other side knows.
fn refusal_that_restarts(
    d: &Arc<Daemon>,
    task: &'static str,
    reason: &str,
    detail: String,
) -> Refusal {
    let d = d.clone();
    Refusal::new(reason, detail).after_send(Box::new(move || {
        Box::pin(async move {
            d.life.go(task, async { exit_for_move() });
        })
    }))
}

#[methods]
impl Daemon {
    pub(super) async fn serve_home_move_check(self: Arc<Self>, conn: Conn, incoming: NewChannel) {
        let d = self.clone();
        self.serve_home_channel(
            "homeMoveCheck",
            &conn,
            incoming,
            move |ctx, incoming| async move {
                bridge::answer(&ctx, incoming, |ctx, raw| async move {
                    let request: CheckRequest = parsed(&raw)?;
                    Ok::<_, String>(d.answer_home_move_check(&ctx, request).await)
                })
                .await;
            },
        );
    }

    pub(super) async fn serve_home_move_stage(self: Arc<Self>, conn: Conn, incoming: NewChannel) {
        let (d, bridge) = (self.clone(), conn.clone());
        self.serve_home_channel(
            "homeMoveStage",
            &conn,
            incoming,
            move |ctx, incoming| async move {
                d.receive_home_move_stage(&ctx, &bridge, incoming).await;
            },
        );
    }

    pub(super) async fn serve_home_move_commit(self: Arc<Self>, conn: Conn, incoming: NewChannel) {
        let (d, bridge) = (self.clone(), conn.clone());
        self.serve_home_channel(
            "homeMoveCommit",
            &conn,
            incoming,
            move |ctx, incoming| async move {
                bridge::answer(&ctx, incoming, |_, raw| async move {
                    let request: MoveRequest = parsed(&raw)?;
                    d.commit_staged_home(&request.id).await?;
                    let life = d.life.clone();
                    d.life.go("homeMoveRestart", async move {
                        tokio::select! {
                            () = bridge.done() => exit_for_move(),
                            () = life.done().cancelled() => {}
                        }
                    });
                    Ok::<_, String>(())
                })
                .await;
            },
        );
    }

    pub(super) async fn serve_home_move_abort(self: Arc<Self>, conn: Conn, incoming: NewChannel) {
        let d = self.clone();
        self.serve_home_channel(
            "homeMoveAbort",
            &conn,
            incoming,
            move |ctx, incoming| async move {
                bridge::answer(&ctx, incoming, |_, raw| async move {
                    let request: MoveRequest = parsed(&raw)?;
                    d.abort_staged_home(&request.id).await
                })
                .await;
            },
        );
    }

    async fn receive_home_move_stage(&self, ctx: &CancelCtx, conn: &Conn, incoming: NewChannel) {
        let (channel, requests) = incoming.accept();
        let stream = Arc::new(conn.bulk(ctx, channel, requests));
        let mut stream = Blocking::new(stream);
        let reads = stream.clone();
        let (reader, stage) = files::outside(move |_| {
            let mut reader = BufReader::new(reads);
            let stage = line_of(&mut reader).and_then(|line| parsed::<Stage>(&line));
            (reader, stage)
        })
        .await;
        let (id, staged) = match stage {
            Ok(stage) => {
                let id = stage.record.id.clone();
                (id, self.stage_moved_home(stage, reader).await)
            }
            Err(err) => (String::new(), Err(err)),
        };
        if let Err(err) = &staged {
            self.logf(&format!("home move {id}: staging failed: {err}"));
        }
        let error = staged.err().unwrap_or_default();
        files::outside(move |_| {
            let mut reply = golang::json(&Staged { error }).unwrap_or_default();
            reply.push('\n');
            let _ = stream.write_all(reply.as_bytes());
            let _ = io::copy(&mut stream, &mut io::sink());
        })
        .await;
    }

    async fn stage_moved_home(
        &self,
        stage: Stage,
        stream: BufReader<Blocking>,
    ) -> Result<(), String> {
        let Stage {
            record,
            home,
            notebook,
        } = stage;
        let status = self.enrollment_status();
        let id = record.id.clone();
        if record.side != Side::To || record.to.id != self.store.machine_id() {
            return Err(format!("move {id} is not to this machine"));
        }
        if !status.is_outpost() || status.home_id != record.home_id {
            let home = &record.home_id;
            return Err(format!("this machine is not an outpost of home {home}"));
        }
        if !id.starts_with("m-") || id.contains(['/', '\\', '.']) {
            return Err(format!("invalid move id {}", quote(&id)));
        }
        homemove::check_roots(&record.roots)?;
        let Ok(_target) = self.home.moves.target.try_lock() else {
            return Err(TARGET_BUSY.into());
        };
        if let Some(latest) = self.latest_home_move().await?
            && latest.side == Side::To
            && latest.step == Step::Committed
        {
            let id = latest.id;
            return Err(format!("this machine has already committed move {id}"));
        }
        self.forget_other_staged_moves(&id).await?;
        let (root, dir) = (self.root(), homemove::dir(&self.root(), &id));
        let made = dir.clone();
        files::run(move |fs| {
            let made_dir = fs.create_dir_all(&made, 0o700);
            made_dir.map_err(attnd_base::home::home_move_unit::at("mkdir", &made))
        })
        .await?;
        let from = record.from.name.clone();
        let staged = async {
            let at = root.clone();
            let mut record =
                files::outside(move |fs| receive_files(fs, &at, &record, stream).map(|()| record))
                    .await?;
            self.build_staged_home(&id, home).await?;
            let (at, of) = (root.clone(), id.clone());
            files::run(move |fs| keep_frozen_notebook(fs, &at, &of, &notebook)).await?;
            record.step = Step::Staged;
            self.write_home_move(&record).await
        };
        if let Err(err) = staged.await {
            let _ = files::run(move |fs| fs.remove_dir_all(dir)).await;
            return Err(err);
        }
        self.logf(&format!("home move {id}: staged from {from}"));
        Ok(())
    }

    /// Builds the home.db that this machine will have, once to know that it can. The next start builds it again, from what
    /// this machine has then.
    async fn build_staged_home(&self, id: &str, mut home: MovedHome) -> Result<(), String> {
        home.target_stream = self.analytics_stream_at_home().await;
        let (root, db) = (self.root(), PathBuf::from(config::db_path()));
        let files = MovedHomeFiles {
            snapshot: homemove::snapshot(&root, id).into(),
            target_mirror: Some(db.with_file_name(MIRROR_DB_FILE_NAME)),
            target_home: Some(db),
            out: homemove::staged_database(&root, id).into(),
        };
        let (ctx, schema) = (self.life.ctx(), latest_schema_version());
        let keeps = ctx.clone();
        let built = build_moved_home(ctx, home.clone(), files, schema, move |tx| {
            keep_moved_secrets(&keeps, tx, "", |_| {})
        });
        built
            .await
            .map_err(|err| format!("build the new home's database: {err}"))?;
        let encoded = golang::json(&home).map_err(|err| err.to_string())?;
        let path = moved_home_path(&root, id);
        files::run(move |fs| write_private(fs, &path, encoded.as_bytes())).await
    }

    async fn forget_other_staged_moves(&self, keep: &str) -> Result<(), String> {
        let (root, keep) = (self.root(), keep.to_string());
        files::run(move |fs| {
            let moves = Path::new(&root).join(homemove::DIR_NAME);
            let entries = match fs.read_dir(&moves) {
                Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(()),
                read => read.map_err(attnd_base::home::home_move_unit::at(
                    "open",
                    &moves.to_string_lossy(),
                ))?,
            };
            for entry in entries {
                let name = entry.file_name().to_string_lossy().into_owned();
                if name == keep {
                    continue;
                }
                if let Ok(record) = homemove::read(fs, &root, &name)
                    && record.step == Step::Staged
                {
                    homemove::abort(fs, &root, &record.id)?;
                }
            }
            Ok(())
        })
        .await
    }

    pub(super) async fn abort_staged_home(&self, id: &str) -> Result<(), String> {
        let Ok(_target) = self.home.moves.target.try_lock() else {
            return Err(TARGET_BUSY.into());
        };
        self.forget_home_move(id).await
    }

    /// From here on this machine is the home, from its next start.
    async fn commit_staged_home(self: &Arc<Self>, id: &str) -> Result<(), String> {
        let Ok(_target) = self.home.moves.target.try_lock() else {
            return Err(TARGET_BUSY.into());
        };
        let (root, of) = (self.root(), id.to_string());
        let read = files::run(move |fs| homemove::read(fs, &root, &of)).await;
        let mut record =
            read.map_err(|err| format!("this machine has not staged move {id}: {err}"))?;
        if record.side != Side::To {
            return Err(format!("move {id} is not to this machine"));
        }
        if !matches!(record.step, Step::Committed | Step::Staged) {
            return Err(format!("move {id} is {} here", record.step));
        }
        let was_staged = record.step == Step::Staged;
        if was_staged {
            crashpoint::at("home-move-target-committing").await;
            pausepoint::at(pausepoints::HOME_MOVE_TARGET_INSTALLING_UNIT).await;
        }
        let ctx = CancelCtx::background();
        self.install_home_unit(&ctx)
            .await
            .map_err(|err| format!("install the systemd unit that starts the home: {err}"))?;
        if was_staged && let Err(err) = self.become_home(&mut record).await {
            self.end_notebook_move();
            self.configure_notebook_sync().await;
            return Err(err);
        }
        if let Err(err) = self.start_home_unit(&ctx).await {
            self.logf(&format!(
                "home move {id}: start the systemd unit that starts the home: {err}"
            ));
        }
        self.logf(&format!(
            "home move {id}: committed; restarting as the home"
        ));
        Ok(())
    }

    async fn become_home(self: &Arc<Self>, record: &mut Record) -> Result<(), String> {
        let (root, id) = (self.root(), record.id.clone());
        let frozen = files::run(move |fs| frozen_notebook(fs, &root, &id)).await?;
        let taken = self.take_over_notebook(frozen).await;
        taken.map_err(|err| format!("take over the Notebook: {err}"))?;
        crashpoint::at("home-move-notebook-taken-over").await;
        record.step = Step::Committed;
        self.write_home_move(record).await
    }

    /// Why this machine is not an outpost of a daemon that says it is the home. None when it is no home itself, or another
    /// one.
    pub async fn home_move_admit(self: &Arc<Self>, home: &Identity) -> Option<Refusal> {
        let status = self.enrollment_status();
        if !status.is_home() || home.home_id.is_empty() || home.home_id != status.home_id {
            return None;
        }
        let (name, home_id) = (self.bridge_identity().name, status.home_id);
        let itself = format!("{name} holds home {home_id} itself");
        let Some(record) = self.latest_home_move().await.ok().flatten() else {
            return Some(Refusal::new(HOME, itself));
        };
        let id = record.id.clone();
        let refusal = match (&record.side, &record.step) {
            (Side::To, Step::Applied) if home.daemon_id == record.from.daemon_id => {
                let rolled_back = home.moving.as_ref().is_some_and(|moving| {
                    moving.id == id && moving.step == Step::RolledBack.to_string()
                });
                if !rolled_back {
                    let detail = format!("{name} holds home {home_id} since move {id}");
                    return Some(Refusal::new(MOVED, detail).for_move(&id));
                }
                match self.record_roll_back_of_taken_home(record).await {
                    Ok(()) => refusal_that_restarts(
                        self,
                        "homeMoveRollbackRestart",
                        MOVED,
                        format!("{name} is rolling back move {id}"),
                    )
                    .for_move(&id),
                    Err(err) => Refusal::new(HOME, err),
                }
            }
            (Side::From, Step::Committing) if home.daemon_id == record.to.daemon_id => {
                let to = record.to.name.clone();
                match self.finish_own_commit(record).await {
                    Ok(_) => refusal_that_restarts(
                        self,
                        "homeMoveCommitRestart",
                        HOME,
                        format!("{name} finished move {id} and restarts as an outpost of {to}"),
                    ),
                    Err(err) => Refusal::new(HOME, err),
                }
            }
            (Side::From, Step::RolledBack) if home.daemon_id == record.to.daemon_id => {
                Refusal::new(ROLLED_BACK, format!("{name} rolled back move {id}")).for_move(&id)
            }
            _ => Refusal::new(HOME, itself),
        };
        Some(refusal)
    }

    /// The machine that this home came from refused the last dial. When it has rolled the move back, this one does too.
    pub async fn follow_rolled_back_move(
        self: &Arc<Self>,
        outpost: &str,
        err: Option<&bridge::Error>,
    ) {
        let Some(refusal) = err.and_then(bridge::Error::refusal) else {
            return;
        };
        if refusal.reason != ROLLED_BACK {
            return;
        }
        let latest = self.latest_home_move().await.ok().flatten();
        let Some(record) = latest.filter(|record| {
            record.side == Side::To
                && record.step == Step::Applied
                && record.from.id == outpost
                && refusal.move_id.as_deref() == Some(record.id.as_str())
        }) else {
            return;
        };
        let id = record.id.clone();
        match self.record_roll_back_of_taken_home(record).await {
            Ok(()) => {
                self.life
                    .go("homeMoveRollbackRestart", async { exit_for_move() });
            }
            Err(err) => self.logf(&format!("home move {id}: {err}")),
        }
    }

    async fn record_roll_back_of_taken_home(&self, mut record: Record) -> Result<(), String> {
        record.step = Step::RollingBack;
        self.write_home_move(&record).await?;
        self.logf(&format!(
            "home move {}: {} rolled the move back; rolling back here",
            record.id, record.from.name
        ));
        Ok(())
    }

    /// The new home has bridged to this machine, which was the home before.
    pub async fn finish_move_on_bridge(&self, home: &str) {
        let latest = self.latest_home_move().await.ok().flatten();
        let Some(mut record) = latest.filter(|record| {
            record.side == Side::From && record.step == Step::Applied && record.to.daemon_id == home
        }) else {
            return;
        };
        record.step = Step::Done;
        let id = &record.id;
        if let Err(err) = self.write_home_move(&record).await {
            return self.logf(&format!("home move {id}: record it done: {err}"));
        }
        self.end_notebook_move();
        if let Err(err) = forget_secrets_in_keychain(&self.daemon_instance_id).await {
            self.logf(&format!(
                "home move {id}: forget the moved home's secrets in the keychain: {err}"
            ));
        }
        if let Err(err) = self.remove_home_unit(self.life.ctx()).await {
            self.logf(&format!(
                "home move {id}: remove the systemd unit that started the home: {err}"
            ));
        }
        self.logf(&format!(
            "home move {id}: done; {} runs the home",
            record.to.name
        ));
        pausepoint::at(pausepoints::HOME_MOVE_FINISHED).await;
    }

    /// The machine that gave a rolled back home back is an outpost again.
    pub async fn home_returned(self: &Arc<Self>, outpost: &str) {
        if self.role.yielded().is_none() {
            return;
        }
        let latest = self.latest_home_move().await.ok().flatten();
        let Some(mut record) = latest.filter(|record| {
            record.side == Side::From && record.step == Step::RolledBack && record.to.id == outpost
        }) else {
            return;
        };
        record.target_returned = true;
        let (id, to) = (&record.id, &record.to.name);
        if let Err(err) = self.write_home_move(&record).await {
            return self.logf(&format!(
                "home move {id}: record that {to} gave the home back: {err}"
            ));
        }
        self.logf(&format!(
            "home move {id}: {to} is an outpost again; running the home"
        ));
        self.end_home_hold().await;
        self.settle_ended_move().await;
    }

    async fn analytics_stream_at_home(&self) -> String {
        match self.analytics_secret().await {
            Ok(secret) if !secret.is_empty() => {
                let machine = hash_subject(&secret, &self.enrollment_status().daemon_id);
                Stream(String::new()).on_machine(&machine).0
            }
            _ => String::new(),
        }
    }
}
