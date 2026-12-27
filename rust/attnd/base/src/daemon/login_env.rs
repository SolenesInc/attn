use std::sync::Arc;

use attn_harness::harness::environ;
use attn_machine::login_shell::{read_login_shell_env, user_login_shell};
use attn_rt::{CancelCtx, files};

use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::login_env::{Answer, Capture, Captures, LoginEnv};

#[methods]
impl Capture {
    async fn wait(&self, ctx: &CancelCtx) -> Result<&Answer, String> {
        if self.answer.get().is_none() {
            let ended = ctx.wait(self.done.cancelled()).await;
            ended.map_err(|err| err.to_string())?;
        }
        Ok(self
            .answer
            .get()
            .expect("a capture answers before it is done"))
    }
}

#[methods]
impl LoginEnv {
    pub fn begin(self: &Arc<Self>) {
        let mut captures = self.captures.lock();
        if captures.running.is_none() && captures.latest.is_none() {
            self.start(&mut captures);
        }
    }

    fn start(self: &Arc<Self>, captures: &mut Captures) -> Arc<Capture> {
        let capture = Arc::new(Capture::default());
        captures.running = Some(capture.clone());
        let (env, running) = (self.clone(), capture.clone());
        let started = self.life.go("captureLoginEnv", async move {
            let answer = env.capture().await;
            env.settle(&mut env.captures.lock(), running, answer);
        });
        if !started {
            let err = self.life.ctx().err().map(|err| err.to_string());
            let refused = Answer {
                err,
                ..Answer::default()
            };
            self.settle(captures, capture.clone(), refused);
        }
        capture
    }

    async fn capture(&self) -> Answer {
        let shell = files::outside(move |fs| user_login_shell(fs)).await;
        let read = match shell.is_empty() {
            true => Ok(Vec::new()),
            false => read_login_shell_env(self.life.ctx(), &shell, &environ()).await,
        };
        match read {
            Ok(env) => {
                let vars = env.len();
                (self.log)(format!(
                    "login environment captured: shell={shell} vars={vars}"
                ));
                Answer {
                    shell,
                    env,
                    err: None,
                }
            }
            Err(err) => {
                (self.log)(format!(
                    "login environment capture failed for {shell}: {err}"
                ));
                Answer {
                    shell,
                    env: Vec::new(),
                    err: Some(err),
                }
            }
        }
    }

    fn settle(&self, captures: &mut Captures, capture: Arc<Capture>, answer: Answer) {
        let _ = capture.answer.set(answer);
        capture.done.cancel();
        captures.running = None;
        captures.latest = Some(capture);
        self.settled.notify_one();
    }

    /// What the shell said last, also when it failed. Waits only for the first.
    pub async fn latest(self: &Arc<Self>, ctx: &CancelCtx) -> Vec<String> {
        self.begin();
        let capture = {
            let captures = self.captures.lock();
            captures.latest.clone().or(captures.running.clone())
        };
        let capture = capture.expect("a capture began");
        capture
            .wait(ctx)
            .await
            .map(|answer| answer.env.clone())
            .unwrap_or_default()
    }
}

#[methods]
impl Daemon {
    pub async fn latest_login_env(&self) -> Vec<String> {
        self.login_env.latest(self.life.ctx()).await
    }
}
