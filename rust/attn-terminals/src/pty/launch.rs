use attn_foundation::launchcontract::PreparedLaunchAttempt;
use attn_foundation::launchenv::{
    self, active_attn_executable, first_executable_path, look_path, merge_environment, without,
};
use attn_harness::harness::environ;
use attn_machine::login_shell::{preferred_shell_candidates, user_login_shell};
use attn_rt::files::{self, Outside};
use attn_rt::golang::filepath::{base, dir, join, split_list};
use attn_rt::golang::text::to_lower;
use attn_rt::pausepoint;

use super::shell_startup::{prepare_shell_pane_launch, shell_quote};

#[derive(Clone, Debug, Default)]
pub struct SpawnOptions {
    pub host_name: String,
    pub id: String,
    pub cwd: String,
    pub agent: String,
    pub agent_login_shell: bool,
    pub agent_argv: Vec<String>,
    pub shell: String,
    pub agent_env: Vec<String>,
    pub external_cwd: String,
    pub daemon_env: Vec<String>,
    pub login_shell_env: Vec<String>,
}

impl SpawnOptions {
    pub fn working_directory(&self) -> &str {
        match self.external_cwd.trim() {
            "" => &self.cwd,
            _ => &self.external_cwd,
        }
    }
}

/// What a launch takes from the process and the account it runs in.
#[derive(Clone, Debug, Default)]
pub struct Machine {
    pub env: Vec<String>,
    /// The attn that a terminal runs.
    pub attn: String,
    pub login_shell: String,
}

impl Machine {
    pub fn this(fs: &Outside) -> Machine {
        Machine {
            env: environ(),
            attn: active_attn_executable(fs),
            login_shell: user_login_shell(fs),
        }
    }
}

/// The commands to try, in order. Dropping it removes the startup files of each.
#[derive(Debug, Default)]
pub struct PreparedLaunch {
    pub agent: String,
    pub attempts: Vec<PreparedLaunchAttempt>,
}

impl PreparedLaunch {
    /// Leaves the startup files of the attempt that runs. Its shell reads them.
    pub fn keep(&mut self, attempt: usize) {
        if let Some(attempt) = self.attempts.get_mut(attempt) {
            attempt.cleanup_dir.clear();
        }
    }
}

impl Drop for PreparedLaunch {
    fn drop(&mut self) {
        let dirs = self.attempts.iter_mut();
        let dirs: Vec<String> = dirs
            .map(|attempt| std::mem::take(&mut attempt.cleanup_dir))
            .filter(|dir| !dir.is_empty())
            .collect();
        if !dirs.is_empty() {
            drop(files::start(move |fs| {
                for dir in dirs {
                    let _ = fs.remove_dir_all(dir);
                }
            }));
        }
    }
}

/// `known` says whether attn has a harness of that name.
pub fn prepare_launch(
    fs: &Outside,
    machine: &Machine,
    opts: &SpawnOptions,
    known: impl Fn(&str) -> bool,
    logf: impl Fn(String),
) -> Result<PreparedLaunch, String> {
    let agent = launch_agent(&opts.agent, !opts.agent_argv.is_empty(), known)?;
    if agent != "shell" && opts.agent_argv.is_empty() {
        return Err("missing prepared agent command".into());
    }
    let env = build_spawn_env(machine, opts, &agent);
    let mut shells = preferred_shell_candidates(&machine.login_shell);
    if !opts.shell.is_empty() {
        shells = vec![opts.shell.clone()];
    }
    if !opts.agent_argv.is_empty() && !opts.agent_login_shell {
        shells.truncate(1);
    }
    let mut prepared = PreparedLaunch {
        agent,
        attempts: Vec::new(),
    };
    let mut failures = Vec::new();
    for shell in shells {
        let command = if opts.agent_argv.is_empty() {
            match prepare_shell_pane_launch(fs, &shell, &env, &attn_dir_of(&machine.attn)) {
                Ok(launch) => launch,
                Err(why) => {
                    logf(format!(
                        "pty launch: could not prepare shell={shell}: {why}; trying fallback shell"
                    ));
                    failures.push(format!("{shell}: {why}"));
                    continue;
                }
            }
        } else {
            build_spawn_command(fs, opts, &shell, &env)
        };
        prepared.attempts.push(PreparedLaunchAttempt {
            executable: executable_of(fs, &command.args[0]),
            args: command.args,
            env: command.env,
            cwd: opts.working_directory().into(),
            cleanup_dir: command.overlay_dir,
            shell_path: shell,
        });
    }
    if prepared.attempts.is_empty() {
        let failures = failures.join("; ");
        return Err(format!("no terminal shell could be prepared: {failures}"));
    }
    Ok(prepared)
}

/// A command with its own name first, as the process gets it.
#[derive(Debug, Default)]
pub struct Command {
    pub args: Vec<String>,
    pub env: Vec<String>,
    pub overlay_dir: String,
}

impl Command {
    pub fn new(args: &[&str], env: Vec<String>) -> Command {
        Command {
            args: args.iter().map(|arg| arg.to_string()).collect(),
            env,
            overlay_dir: String::new(),
        }
    }
}

/// Go's exec.Command: a bare name runs the program of that name on the daemon's own PATH.
fn executable_of(fs: &Outside, name: &str) -> String {
    let found = (base(name) == name).then(|| look_path(fs, name)).flatten();
    found.unwrap_or_else(|| name.into())
}

fn attn_dir_of(attn: &str) -> String {
    match dir(attn) {
        dir if dir == "." => String::new(),
        dir => dir,
    }
}

fn launch_agent(
    agent: &str,
    external: bool,
    known: impl Fn(&str) -> bool,
) -> Result<String, String> {
    let name = to_lower(agent).trim().to_string();
    if name == "shell" || external || known(&name) {
        return Ok(name);
    }
    let agent = attn_rt::golang::quote(agent);
    Err(format!("a launch of agent {agent} has no command to run"))
}

fn build_spawn_command(fs: &Outside, opts: &SpawnOptions, shell: &str, env: &[String]) -> Command {
    if opts.agent_login_shell {
        let path = env.iter().find(|entry| entry.starts_with("PATH="));
        let path: Vec<String> = path.into_iter().cloned().collect();
        let overlay = merge_environment(&path, &opts.agent_env);
        return login_shell_command(shell, &opts.agent_argv, env, &overlay);
    }
    let mut args = opts.agent_argv.clone();
    if let Some(found) = resolve_command_path(fs, &args[0], env) {
        args[0] = found;
    }
    Command {
        args,
        env: env.to_vec(),
        overlay_dir: String::new(),
    }
}

const POST_LOGIN_ENV: &str = "ATTN_POST_LOGIN_ENV";

/// Runs the command inside the login shell. What must win over the startup files is exported after them.
fn login_shell_command(
    shell: &str,
    argv: &[String],
    env: &[String],
    overlay: &[String],
) -> Command {
    let inner = format!(r#"eval "${POST_LOGIN_ENV}"; unset {POST_LOGIN_ENV}; exec "$@""#);
    let mut args = vec![shell, "-l", "-c"];
    if base(shell) == "fish" {
        args.push("exec $argv");
    } else {
        args.extend([r#"exec "$@""#, "attn-agent"]);
    }
    args.extend(["/bin/sh", "-c", &inner, "attn-agent"]);
    args.extend(argv.iter().map(String::as_str));
    let exports = format!("{POST_LOGIN_ENV}={}", post_login_exports(overlay));
    Command::new(&args, merge_environment(env, &[exports]))
}

fn post_login_exports(overlay: &[String]) -> String {
    let set = overlay
        .iter()
        .map(|entry| entry.split_once('=').unwrap_or((entry, "")));
    set.filter(|(name, _)| is_shell_variable(name))
        .map(|(name, value)| format!("export {name}={}\n", shell_quote(value)))
        .collect()
}

fn is_shell_variable(name: &str) -> bool {
    !name.starts_with(|c: char| c.is_ascii_digit())
        && !name.is_empty()
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// The program that a bare name runs on the PATH of that environment.
pub fn resolve_command_path(fs: &Outside, command: &str, env: &[String]) -> Option<String> {
    let command = command.trim();
    if command.is_empty() || command.contains('/') {
        return None;
    }
    let path = env.iter().find_map(|entry| entry.strip_prefix("PATH="))?;
    let candidates = split_list(path).into_iter().map(|dir| match dir {
        "" => format!("./{command}"),
        dir => join(&[dir, command]),
    });
    first_executable_path(fs, candidates.collect::<Vec<_>>())
}

fn build_spawn_env(machine: &Machine, opts: &SpawnOptions, agent: &str) -> Vec<String> {
    let points = [pausepoint::ENV_POINTS, pausepoint::ENV_SOCKET];
    let env = without(
        &merge_environment(&machine.env, &opts.login_shell_env),
        &[points[0], points[1], "NO_COLOR", "TERM_PROGRAM_VERSION"],
    );
    let terminal = [
        "TERM=xterm-256color",
        "TERM_PROGRAM=ghostty",
        "COLORTERM=truecolor",
    ];
    let env = merge_environment(&env, &terminal.map(String::from));
    let mut inside = launchenv::Agent {
        attn: machine.attn.clone(),
        own: without(&opts.agent_env, &points),
        routing: opts.daemon_env.clone(),
        ..launchenv::Agent::default()
    };
    if agent != "shell" {
        inside.name = agent.into();
        inside.caller = opts.id.clone();
    }
    let env = without(&inside.env(&env), &["ATTN_HOST", "ATTN_PTY_HOST_NAME"]);
    if agent != "shell" || opts.host_name.is_empty() {
        return env;
    }
    merge_environment(&env, &[format!("ATTN_HOST={}", opts.host_name)])
}
