//! Serves tools to agents over HTTP, as the Model Context Protocol asks: each request is one JSON-RPC message.

mod schema;

use std::collections::BTreeMap;

use attn_rt::golang::quote;
use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use http_body_util::{BodyExt, Full, LengthLimitError, Limited};
use hyper::body::{Body, Bytes};
use hyper::header::{ALLOW, CONTENT_TYPE, HeaderValue, X_CONTENT_TYPE_OPTIONS};
use hyper::{Method, Request, Response, StatusCode};
use serde::{Serialize, Serializer};
use serde_json::Value;

use crate::json::{self, Raw, record};

pub use schema::Schema;

type BodyError = Box<dyn std::error::Error + Send + Sync>;

/// A script's answer is at most 55,000 characters, so a request of that size has 18 times the room it needs.
pub const MAX_REQUEST_BYTES: usize = 1 << 20;

const LATEST_PROTOCOL_VERSION: &str = "2025-11-25";
const PROTOCOL_VERSIONS: [&str; 4] = [
    LATEST_PROTOCOL_VERSION,
    "2025-06-18",
    "2025-03-26",
    "2024-11-05",
];

record! {
    Tool {
        name: String = "name",
        title: String = "title" skip_serializing_if,
        description: String = "description" skip_serializing_if,
        input_schema: Raw = "inputSchema",
        annotations: Option<Annotations> = "annotations" skip_serializing_if,
        meta: BTreeMap<String, Value> = "_meta" skip_serializing_if,
    }

    Annotations {
        title: String = "title" skip_serializing_if,
        read_only_hint: bool = "readOnlyHint" skip_serializing_if,
    }

    Asked {
        jsonrpc: String = "jsonrpc",
        id: Raw = "id",
        method: String = "method",
        params: Raw = "params",
    }

    InitializeParams {
        protocol_version: String = "protocolVersion",
    }

    CallParams {
        name: String = "name",
        arguments: Raw = "arguments",
        meta: Raw = "_meta",
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Answer {
    pub content: Vec<Content>,
    #[serde(rename = "isError", skip_serializing_if = "std::ops::Not::not")]
    pub is_error: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Content {
    Text {
        text: String,
    },
    Image {
        #[serde(serialize_with = "in_base64")]
        data: Vec<u8>,
        #[serde(rename = "mimeType")]
        mime_type: String,
    },
}

fn in_base64<S: Serializer>(data: &[u8], to: S) -> Result<S::Ok, S::Error> {
    to.serialize_str(&BASE64_STANDARD.encode(data))
}

pub struct Server {
    name: String,
    version: String,
    tools: Vec<Tool>,
    not_served: Box<dyn Fn(&str) -> String + Send + Sync>,
}

#[derive(Serialize)]
struct Reply {
    jsonrpc: &'static str,
    id: Raw,
    #[serde(flatten)]
    outcome: Outcome,
}

#[derive(Serialize)]
#[serde(rename_all = "lowercase")]
enum Outcome {
    Result(Raw),
    Error(RpcError),
}

#[derive(Debug, Serialize)]
struct RpcError {
    code: i64,
    message: String,
}

const CODE_INVALID_REQUEST: i64 = -32600;
const CODE_METHOD_NOT_FOUND: i64 = -32601;
const CODE_INVALID_PARAMS: i64 = -32602;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Initialized<'a> {
    capabilities: Value,
    instructions: String,
    protocol_version: &'a str,
    server_info: ServerInfo<'a>,
}

#[derive(Serialize)]
struct ServerInfo<'a> {
    name: &'a str,
    version: &'a str,
}

#[derive(Serialize)]
struct Tools<'a> {
    tools: &'a [Tool],
}

/// What to send back, and the method that was asked for, empty when the request was refused before it was read.
pub struct Served {
    pub response: Response<String>,
    pub method: String,
}

fn answered(status: StatusCode, content_type: &'static str, body: String) -> Response<String> {
    let mut response = Response::new(body);
    *response.status_mut() = status;
    if !content_type.is_empty() {
        let content_type = HeaderValue::from_static(content_type);
        response.headers_mut().insert(CONTENT_TYPE, content_type);
    }
    response
}

fn refused(status: StatusCode, why: &str) -> Served {
    let mut response = answered(status, "text/plain; charset=utf-8", format!("{why}\n"));
    let nosniff = HeaderValue::from_static("nosniff");
    response
        .headers_mut()
        .insert(X_CONTENT_TYPE_OPTIONS, nosniff);
    Served {
        response,
        method: String::new(),
    }
}

fn is_json(content_type: Option<&HeaderValue>) -> bool {
    let text = content_type.and_then(|value| value.to_str().ok());
    let media = text.unwrap_or_default().split(';').next();
    media.is_some_and(|media| media.trim().eq_ignore_ascii_case("application/json"))
}

/// The request with all of its body, or the refusal of one that is too long or cannot be read.
pub async fn read_whole<B>(request: Request<B>) -> Result<Request<Full<Bytes>>, Served>
where
    B: Body<Error: Into<BodyError>>,
{
    let (parts, body) = request.into_parts();
    match Limited::new(body, MAX_REQUEST_BYTES).collect().await {
        Ok(body) => Ok(Request::from_parts(parts, Full::new(body.to_bytes()))),
        Err(err) if err.is::<LengthLimitError>() => {
            let why = format!("request body exceeds {MAX_REQUEST_BYTES} bytes");
            Err(refused(StatusCode::PAYLOAD_TOO_LARGE, &why))
        }
        Err(err) => {
            let why = format!("reading the request: {err}");
            Err(refused(StatusCode::BAD_REQUEST, &why))
        }
    }
}

impl Server {
    pub fn new(
        name: &str,
        version: &str,
        mut tools: Vec<Tool>,
        not_served: impl Fn(&str) -> String + Send + Sync + 'static,
    ) -> Server {
        tools.sort_by(|a, b| a.name.cmp(&b.name));
        Server {
            name: name.into(),
            version: version.into(),
            tools,
            not_served: Box::new(not_served),
        }
    }

    /// `call` runs a tool with its arguments and the request's _meta.
    pub async fn serve<B, F>(
        &self,
        request: Request<B>,
        instructions: impl FnOnce() -> String,
        call: impl FnOnce(String, Raw, Raw) -> F,
    ) -> Served
    where
        B: Body<Error: Into<BodyError>>,
        F: Future<Output = Answer>,
    {
        if request.method() != Method::POST {
            let mut served = refused(StatusCode::METHOD_NOT_ALLOWED, "Method Not Allowed");
            let post = HeaderValue::from_static("POST");
            served.response.headers_mut().insert(ALLOW, post);
            return served;
        }
        if !is_json(request.headers().get(CONTENT_TYPE)) {
            return refused(
                StatusCode::UNSUPPORTED_MEDIA_TYPE,
                "Content-Type must be 'application/json'",
            );
        }
        let body = match read_whole(request).await {
            Err(refused) => return refused,
            Ok(whole) => {
                let Ok(body) = whole.into_body().collect().await;
                body.to_bytes()
            }
        };
        let asked: Asked = match json::read_object(&body) {
            Err(err) => {
                let why = format!("a request is one JSON-RPC message: {err}");
                return refused(StatusCode::BAD_REQUEST, &why);
            }
            Ok(asked) => asked,
        };
        let method = asked.method.clone();
        if asked.id.is_missing() || method.is_empty() {
            return Served {
                response: answered(StatusCode::ACCEPTED, "", String::new()),
                method,
            };
        }
        let reply = Reply {
            jsonrpc: "2.0",
            id: asked.id.clone(),
            outcome: match self.answer(&asked, instructions, call).await {
                Ok(result) => Outcome::Result(result),
                Err(error) => Outcome::Error(error),
            },
        };
        let body = json::write(&reply).map_or_else(|_| String::new(), |reply| reply + "\n");
        Served {
            response: answered(StatusCode::OK, "application/json", body),
            method,
        }
    }

    async fn answer<F: Future<Output = Answer>>(
        &self,
        asked: &Asked,
        instructions: impl FnOnce() -> String,
        call: impl FnOnce(String, Raw, Raw) -> F,
    ) -> Result<Raw, RpcError> {
        if asked.jsonrpc != "2.0" {
            return Err(RpcError {
                code: CODE_INVALID_REQUEST,
                message: r#"jsonrpc must be "2.0""#.into(),
            });
        }
        match &asked.method[..] {
            "initialize" => {
                let params: InitializeParams = decode_params(&asked.params)?;
                let known = PROTOCOL_VERSIONS
                    .into_iter()
                    .find(|version| *version == params.protocol_version);
                Ok(Raw::of(&Initialized {
                    capabilities: serde_json::json!({"tools": {}}),
                    instructions: instructions(),
                    protocol_version: known.unwrap_or(LATEST_PROTOCOL_VERSION),
                    server_info: ServerInfo {
                        name: &self.name,
                        version: &self.version,
                    },
                }))
            }
            "ping" => Ok(Raw::of(&serde_json::json!({}))),
            "tools/list" => Ok(Raw::of(&Tools { tools: &self.tools })),
            "tools/call" => {
                let CallParams {
                    name,
                    arguments,
                    meta,
                } = decode_params(&asked.params)?;
                if !self.tools.iter().any(|tool| tool.name == name) {
                    let why = (self.not_served)(&name);
                    return Err(RpcError {
                        code: CODE_INVALID_PARAMS,
                        message: format!("unknown tool {}: {why}", quote(&name)),
                    });
                }
                Ok(Raw::of(&call(name, arguments, meta).await))
            }
            method => {
                let method = quote(method);
                Err(RpcError {
                    code: CODE_METHOD_NOT_FOUND,
                    message: format!(
                        "method {method} is not served; this server answers initialize, ping, tools/list and tools/call"
                    ),
                })
            }
        }
    }
}

fn decode_params<T: serde::de::DeserializeOwned + Default>(raw: &Raw) -> Result<T, RpcError> {
    if raw.is_missing() {
        return Ok(T::default());
    }
    raw.read_object().map_err(|err| RpcError {
        code: CODE_INVALID_PARAMS,
        message: format!("params: {err}"),
    })
}
