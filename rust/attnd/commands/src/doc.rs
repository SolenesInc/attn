use std::fmt::Display;
use std::time::Duration;

use attn::go::json::{compact_escaped, indent};
use attn::go::tabwriter;
use attn_protocol::{DocumentFilter, DocumentQuery, DocumentSort, StoredDocument};
use attn_rt::{gojson, golang};
use attn_schema::json_syntax_error;
use serde::Serialize;
use serde_json::value::RawValue;

use crate::analytics::{UNKNOWN_FLAG, exit, record_usage_error, set_command_path};
use crate::client::{Client, DocWindow, SubscribeError};
use crate::stdout_error;
use attnd_base::commands::output::try_write_stdout;
use attnd_base::{errprintln, outprint, outprintln};

pub fn run(args: &[String]) {
    match args {
        [word, rest @ ..] if word == "watch" => {
            set_command_path("doc watch");
            watch(rest);
        }
        _ => {
            errprintln!("attnd doc: only watch runs here; use attn doc for every other command");
            exit(2);
        }
    }
}

fn fail(err: impl Display) -> ! {
    errprintln!("doc watch: {err}");
    exit(1);
}

fn watch(args: &[String]) -> ! {
    let [namespace, collection, flags @ ..] = args else {
        errprintln!("doc watch: needs <namespace> <collection>");
        exit(2);
    };
    let Watched {
        query,
        as_json,
        resume,
    } = parse_flags(namespace, collection, flags).unwrap_or_else(|err| fail(err));

    let mut held = Vec::new();
    let mut watching = false;
    loop {
        let known = held.clone();
        let subscribed = Client::new().doc_subscribe(&query, &known, |window| {
            watching = true;
            print_window(&window, as_json);
            held = window.documents;
            true
        });
        match subscribed {
            Err(SubscribeError::Ended(ended)) if resume && ended.lost => {}
            Err(SubscribeError::NotStarted(_)) if resume && watching => wait_for_the_daemon(),
            Err(err) => fail(err),
            Ok(()) => {}
        }
    }
}

const RECONNECT_INTERVAL: Duration = Duration::from_millis(200);

fn wait_for_the_daemon() {
    #[expect(
        clippy::disallowed_methods,
        reason = "CLI command sleeps in its own process outside the daemon runtime"
    )]
    std::thread::sleep(RECONNECT_INTERVAL);
}

#[derive(Serialize)]
struct WindowJson<'a> {
    delivery: i64,
    as_of_seq: i64,
    documents: Vec<DocumentJson<'a>>,
    changed: &'a [String],
}

#[derive(Serialize)]
struct DocumentJson<'a> {
    id: &'a str,
    body: Box<RawValue>,
    rev: i64,
    created_at: &'a str,
    updated_at: &'a str,
}

fn document_json(document: &StoredDocument) -> Result<DocumentJson<'_>, String> {
    if let Some(err) = json_syntax_error(document.body.as_bytes()) {
        return Err(format!(
            "json: error calling MarshalJSON for type *jsontext.Value: {err}"
        ));
    }
    Ok(DocumentJson {
        id: &document.id,
        body: RawValue::from_string(compact_escaped(&document.body))
            .map_err(|err| err.to_string())?,
        rev: document.rev,
        created_at: &document.created_at,
        updated_at: &document.updated_at,
    })
}

fn window_json(window: &DocWindow) -> Result<Vec<u8>, String> {
    let documents: Result<_, _> = window.documents.iter().map(document_json).collect();
    let json = golang::json(&WindowJson {
        delivery: window.delivery,
        as_of_seq: window.as_of_seq,
        documents: documents?,
        changed: &window.changed,
    });
    let mut text = indent(json.map_err(|err| err.to_string())?.as_bytes());
    text.push(b'\n');
    Ok(text)
}

fn print_window(window: &DocWindow, as_json: bool) {
    if as_json {
        let written = window_json(window)
            .and_then(|text| try_write_stdout(&text).map_err(|err| stdout_error(&err)));
        if let Err(err) = written {
            errprintln!("doc: encoding output: {err}");
            exit(1);
        }
        return;
    }
    outprintln!(
        "--- delivery {} ({} document(s), {} body(s) sent, as of seq {}) ---",
        window.delivery,
        window.documents.len(),
        window.changed.len(),
        window.as_of_seq
    );
    if window.documents.is_empty() {
        return outprintln!("no documents");
    }
    let mut table = "ID\tREV\tUPDATED\tBODY\n".to_string();
    for document in &window.documents {
        table += &format!(
            "{}\t{}\t{}\t{}\n",
            document.id, document.rev, document.updated_at, document.body
        );
    }
    outprint!("{}", tabwriter::format(&table));
}

struct Watched {
    query: DocumentQuery,
    as_json: bool,
    resume: bool,
}

fn parse_flags(namespace: &str, collection: &str, args: &[String]) -> Result<Watched, String> {
    let mut watched = Watched {
        query: DocumentQuery {
            namespace: namespace.into(),
            collection: collection.into(),
            ..Default::default()
        },
        as_json: false,
        resume: false,
    };
    let query = &mut watched.query;
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        let mut value = || {
            let value = args.next().cloned();
            value.ok_or_else(|| format!("{arg} needs a value"))
        };
        match arg.as_str() {
            "--json" => watched.as_json = true,
            "--resume" => watched.resume = true,
            "--desc" => query.sort.get_or_insert_default().desc = Some(true),
            "--sort" => query.sort.get_or_insert_default().field = value()?,
            "--after" => query.after = Some(value()?),
            "--limit" => {
                let limit = value()?;
                let number = limit
                    .parse()
                    .map_err(|_| format!("--limit {} is not a number", golang::quote(&limit)))?;
                query.limit = Some(number);
            }
            "--where" => {
                let filter = parse_where(&value()?)?;
                query.filters.get_or_insert_default().push(filter);
            }
            _ => {
                record_usage_error("doc watch", UNKNOWN_FLAG);
                return Err(format!("unknown flag {}", golang::quote(arg)));
            }
        }
    }
    let unsorted = |sort: &DocumentSort| sort.field.is_empty();
    if query.sort.as_ref().is_some_and(unsorted) {
        return Err("--desc needs --sort <field>".into());
    }
    Ok(watched)
}

/// The two that hold another one come first.
const OPERATORS: &[(&str, &str)] = &[
    (">=", "gte"),
    ("<=", "lte"),
    ("=", "eq"),
    (">", "gt"),
    ("<", "lt"),
];

fn parse_where(expression: &str) -> Result<DocumentFilter, String> {
    let written = golang::quote(expression);
    for (token, operator) in OPERATORS {
        let Some((field, bound)) = expression.split_once(token) else {
            continue;
        };
        if field.is_empty() {
            return Err(format!("--where {written} has no field name"));
        }
        return Ok(DocumentFilter {
            field: field.into(),
            op: (*operator).into(),
            value_json: bound_as_json(bound),
        });
    }
    Err(format!(
        "--where {written} needs one of = < <= > >= (for example status=pending)"
    ))
}

fn bound_as_json(bound: &str) -> String {
    if gojson::with_value(&golang::tolerant_json(bound.as_bytes()), |_| ()).is_some() {
        return bound.into();
    }
    golang::json(&bound).unwrap_or_default()
}
