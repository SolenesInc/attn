use attn_adapters::builtinfacts;
use attn_foundation::launchenv;
use attn_harness::harness::{HEALTH_HEALTHY, HEALTH_UNHEALTHY, resolve_executable};
use attn_rt::files;
use attn_rt::golang::{filepath, quote, text};

use super::daemon::Agent;
use super::{Check, Launch, Options, ResolvedValue, fail, pass, warn};

/// What attn is built with, and what its scripts call.
const TOOLS: [&str; 6] = ["cargo", "gh", "git", "go", "make", "pnpm"];

impl ResolvedValue {
    fn of(value: &str, source: &str) -> ResolvedValue {
        let value = value.trim();
        let source = match (value, source) {
            ("", _) => "agent_default",
            (_, "") => "explicit",
            (_, source) => source,
        };
        ResolvedValue {
            value: value.into(),
            source: source.into(),
        }
    }
}

impl Launch {
    pub(super) fn of(opts: &Options) -> Launch {
        Launch {
            agent: ResolvedValue {
                value: text::to_lower(opts.agent.trim()),
                source: opts.agent_source.clone(),
            },
            model: ResolvedValue::of(&opts.model, &opts.model_source),
            effort: ResolvedValue::of(&text::to_lower(&opts.effort), &opts.effort_source),
        }
    }

    pub(super) async fn check(&self, agents: &Result<Vec<Agent>, String>) -> Vec<Check> {
        let mut checks = Vec::new();
        let (check, agent) = match agents {
            Ok(agents) => self.listed(agents),
            Err(err) => self.built_in(err),
        };
        checks.push(check);
        let name = quote(&self.agent.value);
        if let Some(agent) = &agent {
            let pins = [
                ("model", &self.model, agent.model_pin),
                ("effort", &self.effort, agent.effort_pin),
            ];
            for (what, asked, takes) in pins {
                if asked.value.is_empty() || takes {
                    continue;
                }
                checks.push(fail(
                    &format!("launch.{what}"),
                    format!("agent {name} does not support {what} pins"),
                    format!("Remove --{what} or select an agent that supports {what} pins."),
                ));
            }
        }
        let mut tools = TOOLS.map(String::from).to_vec();
        if let (Some(agent), Err(_)) = (&agent, agents) {
            tools.push(agent.executable.clone());
        }
        checks.extend(check_tools(tools).await);
        if let (Some(agent), Ok(_)) = (&agent, agents) {
            checks.push(check_health(agent));
        }
        checks
    }

    fn listed(&self, agents: &[Agent]) -> (Check, Option<Agent>) {
        let name = &self.agent.value;
        if let Some(agent) = agents.iter().find(|agent| agent.name == *name) {
            let provided = match &agent.plugin[..] {
                "" => format!("{name} is built into the daemon"),
                plugin => format!("plugin {plugin} provides {name}"),
            };
            return (pass("launch.agent", provided), Some(agent.clone()));
        }
        let names: Vec<&str> = agents.iter().map(|agent| &agent.name[..]).collect();
        let (name, names) = (quote(name), names.join(", "));
        let missing = fail(
            "launch.agent",
            format!("daemon does not provide agent {name}; it provides {names}"),
            "Select one of the daemon's agents with --agent, or install and connect the plugin that provides it.",
        );
        (missing, None)
    }

    fn built_in(&self, err: &str) -> (Check, Option<Agent>) {
        let name = &self.agent.value;
        let Some(facts) = builtinfacts::new_session_adapter(name) else {
            let name = quote(name);
            let unknown = warn(
                "launch.agent",
                format!(
                    "daemon could not list its agents ({err}), so preflight cannot tell whether a plugin provides agent {name}"
                ),
                "Start this instance's daemon from this build and rerun preflight.",
            );
            return (unknown, None);
        };
        let agent = Agent {
            name: name.clone(),
            executable: resolve_executable(&facts.executable.env, "", &facts.executable.default),
            model_pin: facts.options.model_pin,
            effort_pin: facts.options.effort_pin,
            ..Agent::default()
        };
        let checked = warn(
            "launch.agent",
            format!(
                "daemon could not list its agents ({err}); {name} was checked against this CLI's built-in driver instead"
            ),
            "Start this instance's daemon from this build and rerun preflight to check the launch against it.",
        );
        (checked, Some(agent))
    }
}

async fn check_tools(mut tools: Vec<String>) -> Vec<Check> {
    tools.sort();
    tools.dedup();
    files::outside(move |fs| {
        let check = |tool: &String| {
            let name = format!("tool.{}", filepath::base(tool));
            match launchenv::look_path(fs, tool) {
                Some(path) => pass(&name, path),
                None => fail(
                    &name,
                    format!("required tool {} was not found on PATH", quote(tool)),
                    format!(
                        "Install {tool} or configure its executable path, then rerun preflight."
                    ),
                ),
            }
        };
        tools.iter().map(check).collect()
    })
    .await
}

fn check_health(agent: &Agent) -> Check {
    let Agent { name, detail, .. } = agent;
    let check = match &agent.plugin[..] {
        "" => format!("tool.{}", filepath::base(&agent.executable)),
        plugin => format!("plugin.{plugin}"),
    };
    match &agent.health[..] {
        HEALTH_HEALTHY => pass(&check, detail.clone()),
        HEALTH_UNHEALTHY => fail(
            &check,
            format!("daemon cannot launch {name}: {detail}"),
            format!("Install {name} or configure its executable path, then rerun preflight."),
        ),
        _ => warn(
            &check,
            format!("daemon has not confirmed {name} is launchable yet: {detail}"),
            "Wait for the check to finish and rerun preflight.",
        ),
    }
}
