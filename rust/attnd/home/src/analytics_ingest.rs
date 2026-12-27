//! What the home asks of attn-ingest, the server that takes shared analytics.

use std::time::Duration;

use attn_foundation::http::Proxies;
use attn_machine::analytics::{
    Accepted, Batch, RefusalError, Registration, UNKNOWN_INSTALL, write_batch,
};
use attn_network::http;
use attn_network::http::{read_up_to, unanswered};
use attn_rt::CancelCtx;
use attn_rt::golang::{quote, tolerant_text};
use reqwest::Method;
use reqwest::header::AUTHORIZATION;

// Go's own numbers, unmeasured there too.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(2 * 60);

const ANSWER_LIMIT: usize = 64 << 10;

const OK: u16 = 200;

const NO_CONTENT: u16 = 204;

const UNAUTHORIZED: u16 = 401;

#[derive(Debug)]
pub enum IngestError {
    Refused(RefusalError),
    UnknownInstall,
    Failed(String),
}

impl std::fmt::Display for IngestError {
    fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            IngestError::Refused(refusal) => refusal.fmt(to),
            IngestError::UnknownInstall => to.write_str(UNKNOWN_INSTALL),
            IngestError::Failed(why) => to.write_str(why),
        }
    }
}

impl From<String> for IngestError {
    fn from(why: String) -> IngestError {
        IngestError::Failed(why)
    }
}

pub struct Ingest {
    pub url: String,
}

impl Ingest {
    pub async fn register(&self, ctx: &CancelCtx) -> Result<Registration, IngestError> {
        let (status, body) = self
            .ask(ctx, Method::POST, "/v1/installs", "", None)
            .await?;
        if status != OK {
            return Err(IngestError::Refused(RefusalError::of(status, &body)));
        }
        let registration = serde_json::from_slice(&body).ok();
        registration
            .filter(|registration: &Registration| !registration.token.is_empty())
            .ok_or_else(|| {
                let answer = quote(&tolerant_text(&body));
                format!("attn-ingest answered the registration with {answer}").into()
            })
    }

    pub async fn send(
        &self,
        ctx: &CancelCtx,
        token: &str,
        batch: &Batch,
    ) -> Result<Accepted, IngestError> {
        let payload = write_batch(batch).map_err(|err| err.to_string())?;
        let asked = self.ask(ctx, Method::POST, "/v1/events", token, Some(payload));
        let (status, body) = asked.await?;
        match status {
            OK => serde_json::from_slice(&body).map_err(|_| {
                let answer = quote(&tolerant_text(&body));
                format!("attn-ingest answered the batch with {answer}").into()
            }),
            UNAUTHORIZED => Err(IngestError::UnknownInstall),
            _ => Err(IngestError::Refused(RefusalError::of(status, &body))),
        }
    }

    pub async fn delete(&self, ctx: &CancelCtx, token: &str) -> Result<(), IngestError> {
        let asked = self.ask(ctx, Method::DELETE, "/v1/installs/me", token, None);
        let (status, body) = asked.await?;
        match status {
            NO_CONTENT => Ok(()),
            UNAUTHORIZED => Err(IngestError::UnknownInstall),
            _ => {
                let answer = tolerant_text(&body);
                let answer = answer.trim();
                Err(format!("attn-ingest answered the delete with {status}: {answer}").into())
            }
        }
    }

    pub async fn ask(
        &self,
        ctx: &CancelCtx,
        method: Method,
        path: &str,
        token: &str,
        payload: Option<Vec<u8>>,
    ) -> Result<(u16, Vec<u8>), String> {
        let url = format!("{}{path}", self.url);
        let named = match method {
            Method::DELETE => "Delete",
            _ => "Post",
        };
        let unreached = |why: String| format!("could not reach attn-ingest at {}: {why}", self.url);
        let mut request = http::client(Proxies::of_environment())
            .await
            .map_err(unreached)?
            .request(method, &url)
            .timeout(REQUEST_TIMEOUT);
        if !token.is_empty() {
            request = request.header(AUTHORIZATION, format!("Bearer {token}"));
        }
        if let Some(payload) = payload {
            request = request.body(payload);
        }
        let ended = |err| unreached(format!("{named} {}: {err}", quote(&url)));
        let answer = ctx.wait(request.send()).await.map_err(ended)?;
        let mut answer = answer.map_err(|err| unreached(unanswered(named, &url, &err)))?;
        let status = answer.status().as_u16();
        let body = ctx.wait(read_up_to(&mut answer, ANSWER_LIMIT)).await;
        let body = body.map_err(|err| err.to_string())??;
        Ok((status, body))
    }
}
