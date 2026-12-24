use super::Command;

/// Runs an agent through a shell that picks its program: the one named, else the one that the environment names, else the
/// command's own.
pub fn direct_command(
    executable_env: &str,
    explicit_executable: &str,
    command: &[String],
    env: &[String],
) -> Command {
    let shell = [
        "/bin/sh",
        "-c",
        DIRECT_LAUNCH_SCRIPT,
        "attn-agent",
        executable_env,
        explicit_executable,
    ];
    let name = |entry: &str| {
        entry
            .split_once('=')
            .map_or(entry, |(name, _)| name)
            .to_string()
    };
    let kept = env.iter().filter(|entry| name(entry) != executable_env);
    Command {
        argv: shell
            .map(String::from)
            .into_iter()
            .chain(command.iter().cloned())
            .collect(),
        env: kept.cloned().collect(),
        login_shell: true,
        ..Command::default()
    }
}

const DIRECT_LAUNCH_SCRIPT: &str = r#"
trim_space() {
 trimmed=${1#"${1%%[![:space:]]*}"}
 trimmed=${trimmed%"${trimmed##*[![:space:]]}"}
}
executable_var=$1
explicit_executable=$2
shift 2
eval "inherited_executable=\${$executable_var-}"
trim_space "$inherited_executable"
executable=${explicit_executable:-${trimmed:-$1}}
shift
export "$executable_var=$executable"
exec "$executable" "$@"
"#;
