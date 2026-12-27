//! attn's page around an artifact, in a browser: it shows the versions, and takes comments on them.

use std::sync::{Arc, LazyLock};

use attn_network::answers::{HttpBody, answer};
use attn_protocol::{ArtifactComment, ArtifactCommentMessage, ArtifactWindow};
use attn_rt::gojson;
use attn_rt::golang::zero_if_null;
use http_body_util::BodyExt;
use hyper::body::Incoming;
use hyper::header::{CONTENT_SECURITY_POLICY, HeaderValue, ORIGIN};
use hyper::{Method, Request, Response, StatusCode};
use regex::bytes::Regex;
use serde::Deserialize;

use crate::artifacts::{host_of, typed_answer};
use crate::prelude::*;
use attnd_base::daemon::websocket::http_error;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

pub const PICK_PATH: &str = "/pick/";

const COMMENT_PATH: &str = "/comment";

const PAGE: &str = include_str!("../../../../internal/daemon/artifact_page/page.html");

const SCRIPT: &str = include_str!("../../../../internal/daemon/artifact_page/page.js");

const STYLE: &str = include_str!("../../../../internal/daemon/artifact_page/page.css");

const PICK_LAYER: &str = include_str!("../../../../internal/daemon/artifact_page/pick.js");

static DOCTYPE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^\x{FEFF}?(?:[\t\n\f\r ]|<!--(?s-u:.)*?-->)*<!doctype(?-u:[^>])*>")
        .expect("the pattern is fixed")
});

#[derive(Default, Deserialize)]
#[serde(default)]
struct Batch {
    #[serde(deserialize_with = "zero_if_null")]
    window: ArtifactWindow,
    #[serde(deserialize_with = "zero_if_null")]
    comments: Vec<ArtifactComment>,
}

/// The page with the script that lets the user pick an element of it. It stays behind the doctype, which decides how a
/// browser lays the page out.
pub fn with_pick_layer(page: &[u8]) -> Vec<u8> {
    let at = DOCTYPE.find(page).map_or(0, |doctype| doctype.end());
    let layer = ["<script>", PICK_LAYER, "</script>"].concat();
    [&page[..at], layer.as_bytes(), &page[at..]].concat()
}

/// Go's html.EscapeString.
fn escaped(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('\'', "&#39;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&#34;")
}

fn page_policy(host: &str) -> String {
    let host = host.to_lowercase();
    let artifact_host = host.split_once('.').map_or("", |(_, rest)| rest);
    format!(
        "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self'; connect-src 'self'; frame-src http://{artifact_host}; frame-ancestors 'none'; base-uri 'none'; form-action 'none'"
    )
}

#[methods]
impl Daemon {
    pub(super) async fn serve_artifact_page(
        self: &Arc<Self>,
        request: Request<Incoming>,
        id: &str,
    ) -> Response<HttpBody> {
        if request.method() == Method::POST && request.uri().path() == COMMENT_PATH {
            let (d, id) = (self.clone(), id.to_owned());
            let answered = self.to_its_end("artifactComment", async move {
                d.serve_artifact_page_comment(request, &id).await
            });
            return answered.await.unwrap_or_else(|err| {
                http_error(StatusCode::SERVICE_UNAVAILABLE, &err.to_string())
            });
        }
        if !matches!(*request.method(), Method::GET | Method::HEAD) {
            let why = "an artifact's page only takes its comments";
            return http_error(StatusCode::METHOD_NOT_ALLOWED, why);
        }
        let artifact = match self.served_artifact(id).await {
            Ok(artifact) => artifact,
            Err(refused) => return refused,
        };
        match request.uri().path() {
            "/" => {
                let page = PAGE.replace("{{name}}", &escaped(&artifact.name));
                let mut response = typed_answer("text/html; charset=utf-8", page);
                if let Ok(policy) = HeaderValue::try_from(page_policy(host_of(&request))) {
                    let headers = response.headers_mut();
                    headers.insert(CONTENT_SECURITY_POLICY, policy);
                }
                response
            }
            "/page.js" => typed_answer("text/javascript; charset=utf-8", SCRIPT),
            "/page.css" => typed_answer("text/css; charset=utf-8", STYLE),
            "/events" => self.serve_artifact_events(&artifact),
            _ => {
                let why = "an artifact's page only serves the page, its events and its comments";
                http_error(StatusCode::NOT_FOUND, why)
            }
        }
    }

    async fn serve_artifact_page_comment(
        self: &Arc<Self>,
        request: Request<Incoming>,
        id: &str,
    ) -> Response<HttpBody> {
        let origin = request.headers().get(ORIGIN);
        let origin = origin.map(HeaderValue::as_bytes).unwrap_or_default();
        let own = format!("http://{}", host_of(&request));
        if !origin.eq_ignore_ascii_case(own.as_bytes()) {
            let why = "only the artifact's page sends comments on it";
            return http_error(StatusCode::FORBIDDEN, why);
        }
        let artifact = match self.served_artifact(id).await {
            Ok(artifact) => artifact,
            Err(refused) => return refused,
        };
        let not_json = |err: &dyn std::fmt::Display| {
            let why = format!("the comments are not JSON: {err}");
            http_error(StatusCode::BAD_REQUEST, &why)
        };
        let body = match request.into_body().collect().await {
            Ok(body) => body.to_bytes(),
            Err(err) => return not_json(&err),
        };
        let batch: Batch = match gojson::parse(&body) {
            Ok(batch) => batch,
            Err(err) => return not_json(&err),
        };
        let comment = ArtifactCommentMessage {
            artifact_id: artifact.id,
            window: batch.window,
            comments: batch.comments,
            ..ArtifactCommentMessage::default()
        };
        match self
            .comment_on_artifact(&artifact.profile_id, &comment)
            .await
        {
            Ok(()) => answer(StatusCode::NO_CONTENT, ""),
            Err(err) => http_error(StatusCode::UNPROCESSABLE_ENTITY, &err.to_string()),
        }
    }
}
