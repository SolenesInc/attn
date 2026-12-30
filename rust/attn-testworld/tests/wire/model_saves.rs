#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]

use std::cell::Cell;

use attn_protocol::AutomationDefinitionSummary;
use attn_testworld::{App, CLAUDE, Client, World};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

const DEFAULT: &str = "claude-opus-fake";
const OTHER: &str = "claude-sonnet-fake";

const PLACES: [&str; 6] = [
    "crew set",
    "delegate roles set",
    "automation model",
    "automation advisor",
    "default_terminal_model_claude",
    "new_chat_model",
];

struct Saves {
    w: World,
    app: App,
    cli: Client,
    automation: Cell<i64>,
    edits: Cell<usize>,
}

impl Saves {
    fn new(mut w: World) -> Saves {
        let (app, cli) = (w.app(), w.client());
        app.set("chat_agents_enabled", "true");
        app.set("new_chat_harness", CLAUDE);
        let args = json!({"name": "Trellis", "agent": CLAUDE});
        let _: Value = cli.run("crew create", args);
        let args = json!({"target": "checker", "name": "Checker", "agent": CLAUDE, "description": "Checks"});
        let _: Value = cli.run("delegate roles add", args);
        std::fs::create_dir_all(w.path("shop")).unwrap();
        Saves {
            w,
            app,
            cli,
            automation: Cell::new(0),
            edits: Cell::new(0),
        }
    }

    /// Saves the model at the place, together with another field that differs each time.
    fn save(&self, place: &str, model: &str) -> Result<(), String> {
        self.edits.set(self.edits.get() + 1);
        let words = format!("edit {}", self.edits.get());
        match place {
            "crew set" => {
                let icon = ["bug", "spark"][self.edits.get() % 2];
                let args = json!({"member": "trellis", "model": model, "icon": icon});
                self.run::<Value>(place, args).map(drop)
            }
            "delegate roles set" => {
                let args = json!({"target": "checker", "model": model, "description": words});
                self.run::<Value>(place, args).map(drop)
            }
            "automation model" => self.apply(&words, json!({"driver": CLAUDE, "model": model})),
            "automation advisor" => self.apply(&words, json!({"driver": CLAUDE, "advisor": model})),
            setting => {
                let told = self.app.try_set(setting, model);
                match told.success {
                    Some(true) => Ok(()),
                    _ => Err(told.error.unwrap_or_default()),
                }
            }
        }
    }

    fn run<T: DeserializeOwned>(&self, command: &str, args: Value) -> Result<T, String> {
        let ran = self.cli.try_run(command, args);
        ran.map_err(|refused| refused.message)
    }

    fn apply(&self, prompt: &str, launch: Value) -> Result<(), String> {
        let mut definition = json!({
            "api_version": "attn.dev/automations/v1alpha1",
            "name": "Nightly check",
            "trigger": {"type": "manual"},
            "prompt": prompt,
            "launch": launch,
            "location": {"type": "directory", "path": self.w.path("shop")},
        });
        if self.automation.get() != 0 {
            definition["id"] = self.automation.get().into();
        }
        let args = json!({"definition": definition.to_string()});
        let made = self.run::<AutomationDefinitionSummary>("automation apply", args)?;
        self.automation.set(made.id);
        Ok(())
    }

    fn refused(&self, place: &str, model: &str, listed: &[&str]) {
        let why = self.save(place, model).expect_err(place);
        let said = format!("offers no model \"{model}\"");
        assert!(why.contains(&said), "{place}: {why}");
        for listed in listed {
            assert!(why.contains(listed), "{place} {model}: {why}");
        }
    }
}

#[test]
fn every_place_that_keeps_a_model_refuses_one_that_the_harness_does_not_list() {
    let saves = Saves::new(World::new(&[CLAUDE]));
    for place in PLACES {
        saves.refused(place, "opus", &[DEFAULT, OTHER]);
        saves.refused(place, "claude-nope", &[DEFAULT, OTHER]);
        for model in [OTHER, "default", ""] {
            assert_eq!(saves.save(place, model), Ok(()), "{place} {model:?}");
        }
    }
}

#[test]
fn what_keeps_a_model_that_left_the_list_can_still_be_edited() {
    let saves = Saves::new(World::new(&[CLAUDE]));
    for place in PLACES {
        assert_eq!(saves.save(place, OTHER), Ok(()), "{place}");
        saves.w.claude_lists(&[DEFAULT]);
        saves.refused(place, "opus", &[DEFAULT]);
        saves.refused(place, "claude-haiku-fake", &[DEFAULT]);
        assert_eq!(saves.save(place, OTHER), Ok(()), "{place}");
        saves.w.claude_lists(&[DEFAULT, OTHER]);
        saves.refused(place, "opus", &[DEFAULT, OTHER]);
    }
}

#[test]
fn a_model_is_kept_as_it_was_typed_while_the_harness_lists_none() {
    let w = World::new(&[CLAUDE]);
    w.claude_lists(&[]);
    let saves = Saves::new(w);
    for place in PLACES {
        assert_eq!(saves.save(place, "opus"), Ok(()), "{place}");
    }
}
