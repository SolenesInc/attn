use std::time::SystemTime;

use attn_asks::ask::{
    self, ArtifactNames, Command, Place, Sent, commands, image_paths, image_type, link_targets,
    plain, plain_paragraphs, references, shown_images,
};
use attn_foundation::machinename::Machine;
use attn_foundation::protocol::RefusedError;
use attn_protocol::{Ask, AskAnswer, AskAnswerArtifact, AskPart, AskReply, Attachment};
use attn_rt::golang::{json, parse_rfc3339, quote};
use serde::Deserialize;

use crate::{Go, read, told};

fn opened() -> SystemTime {
    parse_rfc3339("2026-11-21T17:40:12Z").unwrap()
}

fn machine(id: &str, name: &str) -> Machine {
    Machine {
        id: id.into(),
        name: name.into(),
        home: id.is_empty(),
    }
}

fn machines() -> [Machine; 4] {
    [
        machine("", ""),
        machine("h-1", "linuxbox"),
        machine("h-2", "twin"),
        machine("h-3", "Twin"),
    ]
}

const SHOP: Place = Place {
    host: "h-1",
    base_dir: "/shop",
};

fn parts(markdown: &str) -> Vec<AskPart> {
    ask::read(markdown, opened()).unwrap_or_else(|_| {
        vec![AskPart {
            markdown: Some(markdown.into()),
            ..AskPart::default()
        }]
    })
}

fn go_parts(parts: Result<Vec<AskPart>, String>) -> String {
    told(parts.map(|parts| json(&parts).unwrap()))
}

fn refused(err: RefusedError) -> String {
    format!("error: {}: {err}", err.refusal())
}

fn found(markdown: &str, place: Place) -> String {
    match references(markdown, &machines(), place) {
        Ok(found) => format!("{} ", json(&found).unwrap()),
        Err(err) => format!("error: {err}"),
    }
}

/// Go returns what it found before the reference that it refuses. No caller reads it.
fn but_for_what_a_refusal_drops(here: &str, go: &str) -> bool {
    here == go || here.starts_with("error: ") && go.ends_with(&format!(" {here}"))
}

fn command_line(command: &Command) -> String {
    format!(
        "{} {} {} {} {} {} {}",
        command.index,
        quote(&command.text),
        quote(&command.host),
        quote(&command.folder),
        quote(&command.shell),
        command.tail,
        quote(&command.file)
    )
}

#[derive(Deserialize)]
struct Question {
    ask: Ask,
    answers: Option<Vec<AskAnswer>>,
    note: String,
    client: String,
    files: Option<Vec<Attachment>>,
    seen: Option<Vec<AskAnswerArtifact>>,
}

impl Question {
    fn sent(&self) -> Sent<'_> {
        Sent {
            answers: self.answers.as_deref().unwrap_or_default(),
            note: &self.note,
            client: &self.client,
            files: self.files.as_deref().unwrap_or_default(),
            seen: self.seen.as_deref().unwrap_or_default(),
        }
    }
}

#[test]
fn asks_and_answers_are_those_of_go() {
    let mut go = Go::read("ask");
    go.agrees("ask parse", |markdown| {
        go_parts(ask::parse(markdown, opened()))
    });
    go.agrees("ask read", |markdown| {
        go_parts(ask::read(markdown, opened()))
    });
    go.agrees("ask subject", |markdown| ask::subject("", &parts(markdown)));
    go.agrees("ask given subject", |subject| ask::subject(subject, &[]));
    go.agrees("ask plain", plain);
    go.agrees("ask plain paragraphs", |markdown| {
        let paragraphs = plain_paragraphs(markdown);
        let only_words = paragraphs.is_some();
        format!(
            "{only_words} {}",
            json(&paragraphs.unwrap_or_default()).unwrap()
        )
    });
    go.agrees("ask link targets", |markdown| {
        json(&link_targets(markdown)).unwrap()
    });
    go.agrees("ask image paths", |markdown| {
        json(&image_paths(&parts(markdown), "/work/here")).unwrap()
    });
    go.agrees("ask shown images", |markdown| {
        let shown = shown_images("Subject", &parts(markdown), "/work/here");
        shown.map_or_else(refused, |paths| json(&paths).unwrap())
    });
    go.agrees("ask shown in the subject", |subject| {
        refused(shown_images(subject, &[], "").unwrap_err())
    });
    go.agrees_by(
        "ask references",
        |markdown| found(markdown, SHOP),
        but_for_what_a_refusal_drops,
    );
    go.agrees_by(
        "ask references without a folder",
        |markdown| found(markdown, Place::default()),
        but_for_what_a_refusal_drops,
    );
    go.agrees("ask commands", |markdown| {
        let ask = Ask {
            parts: parts(markdown),
            base_dir: "/shop".into(),
            host: Some("h-1".into()),
            references: references(markdown, &machines(), SHOP).ok(),
            ..Ask::default()
        };
        let lines: Vec<String> = commands(&ask).iter().map(command_line).collect();
        lines.join("\n")
    });
    go.agrees("ask image type", |path| {
        image_type(path).unwrap_or_default().into()
    });

    let names = [("art-1", "Two layouts"), ("art-2", "")];
    let names: ArtifactNames = names.map(|(id, name)| (id.into(), name.into())).into();
    go.agrees("ask reply", |question| {
        let question: Question = read(question);
        told(ask::reply(&question.ask, question.sent(), &names))
    });
    go.agrees("ask reply to bot", |question| {
        let question: Question = read(question);
        told(ask::reply_to_bot(&question.ask, question.sent(), &names))
    });
    go.agrees("ask outcome", |question| {
        let mut question: Question = read(question);
        question.ask.reply = Some(AskReply {
            answers: question.answers.take().unwrap_or_default(),
            note: Some(question.note.clone()),
            attachments: question.files.take(),
            dismissed: Some(question.sent().seen.len() == 1),
            ..AskReply::default()
        });
        told(ask::outcome(&question.ask))
    });
    go.agrees("ask awaits", |markdown| {
        ask::awaits_answer(&parts(markdown)).to_string()
    });
    go.agrees("ask follow up", |text| {
        let ask = Ask {
            id: "a-2".into(),
            subject: "Heads \"up\"".into(),
            ..Ask::default()
        };
        told(ask::follow_up(&ask, text))
    });
    go.agrees("ask follow up to bot", |text| {
        told(ask::follow_up_to_bot("The *plan*", text))
    });
    go.agrees("ask run duration", |ms| {
        ask::run_duration(ms.parse().unwrap())
    });
    go.agrees("ask run status", |code| ask::run_status(code.parse().ok()));
    go.all_asked();
}
