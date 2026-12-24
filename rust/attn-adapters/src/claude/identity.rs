const CLAUDE_ENTRYPOINT: &str = "attn";

const CLAUDE_PARENT_SESSION_VARIABLES: [&str; 13] = [
    "CLAUDECODE",
    "CLAUDE_CODE_SESSION_ID",
    "CLAUDE_CODE_HOST_SESSION_ID",
    "CLAUDE_CODE_CHILD_SESSION",
    "CLAUDE_CODE_SESSION_ATTENDED",
    "CLAUDE_CODE_MESSAGING_SOCKET",
    "CLAUDE_CODE_MESSAGING_TOKEN",
    "CLAUDE_CODE_EXECPATH",
    "CLAUDE_CODE_DESKTOP_APP_VERSION",
    "CLAUDE_EFFORT",
    "CLAUDE_PID",
    "CLAUDE_AGENT_SDK_VERSION",
    "CLAUDE_CODE_ENTRYPOINT",
];

pub fn identity(env: &[String]) -> Vec<String> {
    let of_the_parent = |entry: &&String| {
        let name = entry.split_once('=').map_or(&entry[..], |(name, _)| name);
        CLAUDE_PARENT_SESSION_VARIABLES.contains(&name)
    };
    let kept = env.iter().filter(|entry| !of_the_parent(entry));
    let mut named: Vec<String> = kept.cloned().collect();
    named.push(format!("CLAUDE_CODE_ENTRYPOINT={CLAUDE_ENTRYPOINT}"));
    let artifact = "CLAUDE_CODE_ARTIFACT=";
    if !named.iter().any(|entry| entry.starts_with(artifact)) {
        named.push(format!("{artifact}0"));
    }
    named
}
