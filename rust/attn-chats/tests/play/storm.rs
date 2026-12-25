//! Orders, lost daemons and damaged lines at moments that a seed picks, while a recording plays.

use std::time::Duration;

use serde_json::{Value, json};

use super::Stage;

/// How many steps a storm takes at most.
const STEPS: usize = 90;

pub struct Storm {
    state: u64,
    inputs: usize,
    steps: usize,
}

impl Storm {
    pub fn new(seed: u64) -> Storm {
        Storm {
            state: seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ 0x5851_f42d_4c95_7f2d,
            inputs: 0,
            steps: 0,
        }
    }

    pub fn is_over(&mut self) -> bool {
        self.steps += 1;
        self.steps > STEPS
    }

    pub fn below(&mut self, n: usize) -> usize {
        self.state ^= self.state << 13;
        self.state ^= self.state >> 7;
        self.state ^= self.state << 17;
        (self.state >> 11) as usize % n
    }

    pub fn one<'a, T>(&mut self, of: &'a [T]) -> &'a T {
        &of[self.below(of.len())]
    }

    /// Writes the line, sometimes damaged, twice or not at all.
    pub async fn say(&mut self, stage: &mut Stage, line: &str) {
        match self.below(40) {
            0 => {}
            1 => {
                stage.write(line).await;
                stage.write(line).await;
            }
            2 => {
                let mut cut = self.below(line.len().max(1));
                while !line.is_char_boundary(cut) {
                    cut -= 1;
                }
                stage.write(&line[..cut]).await;
            }
            3 => {
                let words = ["null", "7", "[]", "{}", "\"text\"", "-1", "true", "1e400"];
                let word = *self.one(&words);
                let damaged = self.damaged(line, word);
                stage.write(&damaged).await;
            }
            4 => {
                let middle = line.len() / 2;
                let middle = (0..=middle)
                    .rev()
                    .find(|at| line.is_char_boundary(*at))
                    .unwrap();
                stage.write_raw(&line[..middle]).await;
                stage.write_raw(&format!("{}\n", &line[middle..])).await;
            }
            _ => stage.write(line).await,
        }
    }

    /// The line with one of its values replaced.
    fn damaged(&mut self, line: &str, by: &str) -> String {
        let starts: Vec<usize> = line.match_indices(':').map(|(at, _)| at + 1).collect();
        if starts.is_empty() {
            return by.into();
        }
        let start = starts[self.below(starts.len())];
        let rest = &line[start..];
        let mut values = serde_json::Deserializer::from_str(rest).into_iter::<Value>();
        match values.next() {
            Some(Ok(_)) => format!("{}{by}{}", &line[..start], &rest[values.byte_offset()..]),
            _ => line.into(),
        }
    }

    /// Sometimes does something that the recording did not.
    pub async fn blow(&mut self, stage: &mut Stage) {
        if self.below(3) > 0 {
            return;
        }
        self.gust(stage).await;
    }

    async fn gust(&mut self, stage: &mut Stage) {
        match self.below(38) {
            0..=5 => {
                let order = self.input("deliver");
                stage.order(order).await;
            }
            6 => {
                let order = self.input("compact");
                stage.order(order).await;
            }
            7 => {
                stage.order(json!({"do": "canCompact"})).await;
            }
            8 | 9 => {
                let request = format!("storm-stop-{}", self.steps);
                let mut order = json!({"do": "interrupt", "request": request});
                if self.below(2) == 0 {
                    let entry = self.below(9);
                    order["target"] = json!({"conversation": "chat", "entry": entry});
                }
                stage.order(order).await;
            }
            10 => {
                stage.order(json!({"do": "continue"})).await;
            }
            11 => {
                stage.order(json!({"do": "userActed"})).await;
            }
            12 | 13 => {
                let models = [
                    "",
                    "opus",
                    "haiku",
                    "default",
                    "openai/gpt-6.2-codex",
                    "no-such-model",
                ];
                let efforts = ["", "low", "high", "max", "no-such-effort"];
                let (model, effort) = (*self.one(&models), *self.one(&efforts));
                stage
                    .order(json!({"do": "model", "model": model, "effort": effort}))
                    .await;
            }
            14 | 15 => {
                let modes = ["auto", "accept_edits", "yolo", "no-such-mode"];
                stage
                    .order(json!({"do": "mode", "mode": self.one(&modes)}))
                    .await;
            }
            16..=18 => {
                let mut calls = stage.cards();
                calls.push("no-such-call".into());
                let call = calls[0].clone();
                let choice = *self.one(&["now", "session", "always", "refuse"]);
                let patterns = match self.below(2) {
                    0 => json!([]),
                    _ => json!(["touch *"]),
                };
                let words = *self.one(&["", "not like this"]);
                stage
                    .order(json!({"do": "approve", "call": call, "choice": choice, "patterns": patterns, "text": words}))
                    .await;
            }
            19 => {
                stage.order(json!({"do": "sync"})).await;
            }
            20 => {
                let key = format!("card-{}", self.below(3));
                let text = format!("Card {}", self.steps);
                stage
                    .order(json!({"do": "place", "key": key, "module": "notes", "screen": "row", "subject": {"n": self.steps}, "text": text}))
                    .await;
            }
            21 | 22 => {
                let mut order = json!({"do": "rows", "limit": 1 + self.below(8)});
                if self.below(2) == 0 {
                    order["rowsTo"] = self.below(9).into();
                }
                if self.below(3) == 0 {
                    order["rowsFrom"] = self.below(9).into();
                }
                stage.order(order).await;
                stage.order(json!({"do": "rows", "waiting": true})).await;
                stage.order(json!({"do": "rows", "work": "w3"})).await;
            }
            23 => {
                stage.order(json!({"do": "timeline"})).await;
                stage.order(json!({"do": "check"})).await;
                stage.order(json!({"do": "window"})).await;
                let kind = *self.one(&["head", "modified", "events"]);
                let cursor = *self.one(&["", "c1:3:0"]);
                stage
                    .order(json!({"do": "activity", "kind": kind, "cursor": cursor}))
                    .await;
            }
            24 => {
                let order = json!({"do": "page", "limit": 1 + self.below(4), "forward": self.below(2) == 0, "text": self.one(&["", "the"])});
                stage.order(order).await;
            }
            25 => {
                stage.order(json!({"do": "models"})).await;
                stage.order(json!({"do": "health"})).await;
            }
            26 => {
                let version = 2 + self.below(3);
                stage.put(json!({"instructions": format!("Instructions {version}."), "instructionsVersion": version})).await;
                stage.order(json!({"do": "sync"})).await;
            }
            27 => {
                let has_tools = self.below(2) == 0;
                stage.put(json!({"tools": has_tools})).await;
                stage.order(json!({"do": "sync"})).await;
            }
            28 => {
                let notes = match self.below(2) {
                    0 => json!([]),
                    _ => json!(["Another agent finished."]),
                };
                stage.put(json!({"botNotes": notes})).await;
            }
            29 => {
                let why = *self.one(&["", "the profile is closed"]);
                stage.put(json!({"refusesStart": why})).await;
            }
            30 | 31 => {
                let by = *self.one(&[1, 31, 121, 901]);
                stage.advance(Duration::from_secs(by)).await;
            }
            32 | 33 => stage.restart().await,
            34 => {
                let code = *self.one(&[0, 1, 137]);
                stage.exit(code, self.one(&["", "it broke\n"])).await;
            }
            35 => {
                stage.order(json!({"do": "end"})).await;
                let conversation = *self.one(&["", "a-conversation"]);
                stage
                    .order(
                        json!({"do": "launch", "reason": "resume", "conversation": conversation}),
                    )
                    .await;
            }
            36 => {
                let harnesses = ["claude", "codex", "opencode", "agy", "pi", "attnx"];
                let to = *self.one(&harnesses);
                let left = json!({"harness": to, "model": self.one(&["", "opus"]), "effort": ""});
                stage.order(json!({"do": "leave", "to": left})).await;
                stage.follow().await;
            }
            _ => {
                let key = *self.one(&["codex_chat_background_compaction_enabled", "your_name"]);
                let value = *self.one(&["", "true", "false", "Grace"]);
                stage.set(key, value).await;
            }
        }
    }

    fn input(&mut self, what: &str) -> Value {
        self.inputs += 1;
        let texts = [
            "go on",
            "/compact",
            "/no-such-command now",
            "look at @file.rs and\nsay why",
            " ",
        ];
        let mut order = json!({
            "do": what,
            "input": format!("storm-{}", self.inputs),
            "text": self.one(&texts),
            "turn": self.one(&["", "", "steer", "interrupt"]),
            "voice": self.one(&["", "", "attn"]),
        });
        match self.below(9) {
            0 => order["afterTurn"] = true.into(),
            1 => order["pendingApproval"] = true.into(),
            2 => {
                order["pictures"] = json!([{"id": "picture-1", "media_type": "image/png", "data_base64": "iVBORw0KGgo=", "width": 4, "height": 3}]);
            }
            3 => order["from"] = json!({"kind": "agent", "name": "Reviewer", "session": "other"}),
            4 => order["shown"] = "what the person sees".into(),
            5 => order["ask"] = "ask-1".into(),
            6 => order["inTurn"] = true.into(),
            _ => {}
        }
        order
    }
}
