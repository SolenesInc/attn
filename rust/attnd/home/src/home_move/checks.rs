//! What has to hold before a home moves. The home asks, and the machine it is to move to answers for itself.

use std::collections::HashMap;
use std::sync::Arc;

use attn_foundation::config;
use attn_links::bridge::{Conn, Route};
use attn_links::outpostssh::{Client, control_path};
use attn_machine::machinevitals::user_name;
use attn_protocol::{HomeMoveCheck, HomePath};
use attn_rt::{CancelCtx, gojson};
use attn_store::{Machine, PathRemap, TRANSPORT_REVERSE};
use futures_util::future::join_all;
use sha2::{Digest, Sha256};

use crate::home_move::CHECK_CHANNEL;
use crate::home_paths::{FoundPath, checked_home_paths, paths_exist};
use crate::prelude::*;
use attnd_base::machines::outposts::check_destination;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

pub(super) const SSH: &str = "ssh";

const NOTEBOOK_IN_SYNC: &str = "in_sync";

const STOPPING: &str = "daemon is stopping";

gojson::from_json! {
    #[derive(serde::Serialize)]
    pub struct Folder {
        pub id: String,
        pub path: String,
        pub profiles: Vec<String>,
    }

    #[derive(serde::Serialize)]
    pub struct CheckRequest {
        pub ssh: Vec<String>,
        pub folders: Vec<Folder>,
        pub paths: Vec<String>,
    }

    #[derive(serde::Serialize)]
    pub struct CheckAnswer {
        pub checks: Vec<HomeMoveCheck>,
        #[serde(skip_serializing_if = "String::is_empty")]
        pub dial: String,
        pub remaps: Vec<PathRemap>,
        #[serde(skip_serializing_if = "gojson::is_default")]
        pub sleeps: bool,
        pub exists: Vec<bool>,
    }
}

gojson::to_json!(Folder, CheckRequest, CheckAnswer);

/// What the checks found, and what the move needs of it.
pub struct Plan {
    pub target: Machine,
    pub conn: Option<Conn>,
    /// How the machine that is the home now is reached as an outpost.
    pub transport: &'static str,
    pub dial: String,
    pub remaps: Vec<PathRemap>,
    pub checks: Vec<HomeMoveCheck>,
    pub paths: Vec<HomePath>,
    pub sleeps: bool,
    pub target_checked: bool,
}

fn check(name: &str, done: Result<(), String>) -> HomeMoveCheck {
    HomeMoveCheck {
        name: name.into(),
        ok: done.is_ok(),
        detail: done.err(),
        fix: None,
    }
}

fn fixable(name: &str, done: Result<(), String>, fix: &str) -> HomeMoveCheck {
    HomeMoveCheck {
        fix: done.is_err().then(|| fix.into()),
        ..check(name, done)
    }
}

fn account_name() -> Result<String, String> {
    let uid = unsafe { libc::getuid() };
    user_name(uid).ok_or_else(|| format!("user: unknown userid {uid}"))
}

fn short_hash(text: &str) -> String {
    let sum = Sha256::digest(text.as_bytes());
    sum[..4].iter().map(|byte| format!("{byte:02x}")).collect()
}

#[methods]
impl Daemon {
    pub(super) async fn check_home_move(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        target: Machine,
        via: &str,
        paths: &[FoundPath],
    ) -> Plan {
        let conn = self.outpost_conn(&target.id).await;
        let name = target.name.clone();
        let mut plan = Plan {
            target,
            conn: None,
            transport: "",
            dial: String::new(),
            remaps: Vec::new(),
            checks: Vec::new(),
            paths: Vec::new(),
            sleeps: false,
            target_checked: false,
        };
        let failure = conn.as_ref().map(|_| ()).map_err(ToString::to_string);
        plan.checks.push(check("connected", failure));
        let Ok(conn) = conn else {
            return plan;
        };
        plan.conn = Some(conn.clone());
        let own = self.bridge_identity();
        let peer = &conn.peer().build;
        let build = match *peer == own.build {
            true => Ok(()),
            false => Err(format!(
                "{name} runs build {peer}; this home runs {}",
                own.build
            )),
        };
        plan.checks.push(check("build", build));
        let state = self.notebook_peer_state(&conn.peer().daemon_id, &name);
        let notebook = match state.state.as_str() {
            NOTEBOOK_IN_SYNC => Ok(()),
            state => Err(format!(
                "the Notebook on {name} is {state}; wait until it is in sync"
            )),
        };
        plan.checks.push(check("notebook", notebook));
        let rows = match self.store.list_outposts().await {
            Ok(rows) => rows,
            Err(err) => {
                plan.checks.push(check("outposts", Err(err.to_string())));
                return plan;
            }
        };
        let others = rows
            .into_iter()
            .filter(|row| row.id != plan.target.id && !row.reverse());
        let mut ssh: Vec<String> = others.map(|row| row.destination).collect();
        let folders = match self.notebook_folders().await {
            Ok(folders) => folders,
            Err(err) => {
                plan.checks.push(check("notebook", Err(err)));
                return plan;
            }
        };
        let mut reach = Ok(());
        if plan.target.reverse() || !via.is_empty() {
            plan.transport = SSH;
        } else if cfg!(target_os = "macos") {
            plan.transport = TRANSPORT_REVERSE;
            plan.dial.clone_from(&plan.target.destination);
        } else {
            reach = Err(format!(
                "{name} keeps this machine updated over ssh; give --via with the ssh destination by which {name} reaches this machine"
            ));
        }
        if plan.transport == SSH && !via.is_empty() {
            reach = check_destination(via);
            if reach.is_ok() {
                plan.dial = via.into();
                ssh.push(via.into());
            }
        }
        let dials_back = reach.is_ok() && plan.transport == SSH && plan.dial.is_empty();
        let folders = folders.into_iter().map(|folder| Folder {
            id: folder.id,
            path: folder.home_path,
            profiles: folder.profiles,
        });
        let request = CheckRequest {
            ssh,
            folders: folders.collect(),
            paths: paths.iter().map(|found| found.path.path.clone()).collect(),
        };
        let route = Route::default();
        let answer = conn.call(ctx, CHECK_CHANNEL, &request, &route);
        let answer = answer.await.map_err(|err| err.to_string());
        let answer = answer.and_then(|answer| {
            gojson::parse::<CheckAnswer>(answer.text().as_bytes()).map_err(|err| err.to_string())
        });
        let answer = match answer {
            Ok(answer) => answer,
            Err(err) => {
                if reach.is_err() {
                    plan.checks.push(check("reach back", reach));
                }
                plan.checks.push(check("target", Err(err)));
                return plan;
            }
        };
        plan.target_checked = true;
        plan.checks.extend(answer.checks);
        if dials_back {
            plan.dial = answer.dial;
            if plan.dial.is_empty() {
                reach = Err(format!(
                    "{name} dials this home without an ssh destination; give --via with the ssh destination by which {name} reaches this machine"
                ));
            }
        }
        if reach.is_err() || dials_back {
            plan.checks.push(check("reach back", reach));
        }
        let profile_names: HashMap<_, _> = self.home_path_profile_names().await;
        let (remaps, exists) = (&answer.remaps, &answer.exists);
        plan.paths = checked_home_paths(paths, remaps, exists, &own.home, &profile_names);
        plan.remaps = answer.remaps;
        plan.sleeps = answer.sleeps;
        plan
    }

    pub(super) async fn answer_home_move_check(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        request: CheckRequest,
    ) -> CheckAnswer {
        let exists = paths_exist(request.paths).await;
        let own = self.bridge_identity().name;
        let reaches = join_all(request.ssh.iter().map(|destination| {
            let reach = self.reach_over_ssh(ctx, destination, &own);
            async move {
                let reached = self.life.run("homeMoveSSHCheck", reach).await;
                let reached = reached.unwrap_or_else(|| Err(STOPPING.into()));
                check(&format!("ssh {destination}"), reached)
            }
        }));
        let own_checks = async {
            let mut checks = vec![self.gh_check(ctx).await];
            if cfg!(target_os = "linux") {
                checks.push(self.linger_check(ctx).await);
                let args = ["--user", "show-environment"];
                let systemd = self.run_on_this_machine(ctx, "systemctl", &args).await;
                checks.push(check("systemd", systemd));
            }
            let (mut remaps, mut failed) = (Vec::new(), Vec::new());
            for folder in request.folders {
                match self.outpost_notebook_copy(&folder.id).await {
                    Ok(root) => remaps.push(PathRemap {
                        from: folder.path,
                        to: root,
                        profiles: folder.profiles,
                    }),
                    Err(err) => failed.push(err.to_string()),
                }
            }
            let copies = match failed.is_empty() {
                true => Ok(()),
                false => Err(failed.join("; ")),
            };
            checks.push(check("notebook copy", copies));
            (checks, remaps)
        };
        let (mut checks, (own_checks, remaps)) = tokio::join!(reaches, own_checks);
        checks.extend(own_checks);
        CheckAnswer {
            checks,
            dial: self.enrollment_status().dial,
            remaps,
            sleeps: cfg!(target_os = "macos"),
            exists,
        }
    }

    /// Whether this machine reaches the destination with its own ssh, as the home it may become.
    async fn reach_over_ssh(
        &self,
        ctx: &CancelCtx,
        destination: &str,
        own: &str,
    ) -> Result<(), String> {
        let instance = config::instance_label();
        let control = control_path(&instance, &format!("move-{}", short_hash(destination)));
        let client = Client::new(destination, &control, &instance);
        let mut reached = client.ensure_master(ctx).await;
        if reached.is_ok() {
            reached = client.run(ctx, "true").await.map(|_| ());
            let _ = client.exit_master(&ctx.without_cancel()).await;
        }
        reached.map_err(|err| format!("{own} cannot reach {destination} with its own ssh: {err}"))
    }

    async fn gh_check(&self, ctx: &CancelCtx) -> HomeMoveCheck {
        let args = ["auth", "status"];
        let ran = self.run_with_login_env(ctx, "gh", &args).await;
        let signed_in = ran
            .ended
            .map_err(|err| format!("gh auth status: {err}: {}", ran.output.trim()));
        match ran.started {
            true => fixable("gh", signed_in, "gh auth login"),
            false => check("gh", signed_in),
        }
    }

    async fn linger_check(&self, ctx: &CancelCtx) -> HomeMoveCheck {
        let account = match account_name() {
            Ok(account) => account,
            Err(err) => return check("linger", Err(err)),
        };
        let args = ["show-user", &account, "--property=Linger", "--value"];
        let ran = self.run_with_login_env(ctx, "loginctl", &args).await;
        if let Err(err) = ran.ended {
            let why = format!("loginctl show-user {account}: {err}");
            return check("linger", Err(why));
        }
        if ran.output.lines().any(|line| line.trim() == "yes") {
            return check("linger", Ok(()));
        }
        let fix = format!("loginctl enable-linger {account}");
        let off = format!(
            "linger is off for {account}, so the home would stop when the user logs out; run {fix}"
        );
        fixable("linger", Err(off), &fix)
    }
}
