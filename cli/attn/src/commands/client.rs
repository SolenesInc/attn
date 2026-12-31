use super::enrollment;
use super::send::{failed, pair_client, print_compact_list, usage};
use super::support::{
    bool_flag, client, has_help_flag, or_dash, parse_flags, parse_interspersed, string_flag,
};
use super::{Run, Stop, USAGE_UNKNOWN_COMMAND, print_json, print_stdout};
use attn::go::flag::FlagSet;
use attn::go::json;
use attn::go::quote::quote;
use attn::go::tabwriter;
use attn_protocol::{ClientKind, PairedSender, SenderListMessage, SenderUnpairMessage};
use serde::Serialize;
use std::fmt::Write as _;

const HELP: &str = r"usage: attn client pair --name <name> [--json]
       attn client ls [--profile <name|id>] [--kind <sender|mcp>] [--json]
       attn client revoke <id|name> [--profile <name|id>] [--kind <sender|mcp>]
       attn client revoke --all [--profile <name|id>] [--kind <sender|mcp>]
       attn client url [--json]

Manage paired external clients for a profile and show the home daemon's
external MCP endpoint URL.

pair --name <name> [--json]
  ask the user to pair an MCP client. The attn app asks the user to allow or
  deny the name and shows a 4-digit code; this command prints the same code
  and waits. When the user allows it, the command prints the bearer token once.
  Keep the token where other programs cannot read it, such as the macOS
  Keychain. Stopping the command withdraws the request. attn refuses a request
  made from an attn session's environment.
  --json prints two JSON lines: the request (id, name, kind, code,
  requested_at), then {sender, token}.

ls [--profile <name|id>] [--kind <sender|mcp>] [--json]
  list a profile's paired clients: name, kind, id, created, last used.

revoke <id|name> [--profile <name|id>] [--kind <sender|mcp>]
revoke --all [--profile <name|id>] [--kind <sender|mcp>]
  revoke one paired client or all matching clients; their tokens stop working
  at once.

url [--json]
  print the home daemon's loopback MCP URL (http://127.0.0.1:<port>/v1/mcp).
  Refuses on an outpost, because external MCP is served by the home machine.
";

#[derive(Serialize)]
struct UrlOutput<'a> {
    url: &'a str,
}

pub fn run(run: &mut Run<'_>, args: &[String]) -> Result<(), Stop> {
    if args.is_empty() || has_help_flag(args) {
        print_stdout(HELP);
        return Ok(());
    }
    let rest = &args[1..];
    match args[0].as_str() {
        "pair" => {
            run.path = "client pair".to_string();
            pair(run, rest)
        }
        "ls" => {
            run.path = "client ls".to_string();
            list(run, rest)
        }
        "revoke" => {
            run.path = "client revoke".to_string();
            revoke(run, rest)
        }
        "url" => {
            run.path = "client url".to_string();
            url(run, rest)
        }
        other => {
            run.usage_error = Some(USAGE_UNKNOWN_COMMAND);
            eprint!(
                "client: unknown command {}\n{HELP}",
                quote(other.as_bytes())
            );
            Err(Stop(2))
        }
    }
}

pub(super) fn mcp_url(port: &str) -> Result<String, String> {
    let port = port.trim();
    if port.is_empty() || port.parse::<u16>().is_err() {
        return Err(format!(
            "cannot determine the home daemon's HTTP port (got {})",
            quote(port.as_bytes())
        ));
    }
    Ok(format!("http://127.0.0.1:{port}/v1/mcp"))
}

pub(super) fn home_mcp_url(run: &Run<'_>, command: &str) -> Result<String, Stop> {
    enrollment::require_home(&run.paths.attn_dir(), command)?;
    mcp_url(&run.paths.ws_port()).map_err(|message| {
        eprintln!("{command}: {message}");
        Stop(1)
    })
}

fn parse_kind(raw: &str) -> Result<Option<ClientKind>, String> {
    let kind = raw.trim();
    if kind.is_empty() {
        return Ok(None);
    }
    match ClientKind::parse_known(kind) {
        Some(kind @ (ClientKind::Sender | ClientKind::Mcp)) => Ok(Some(kind)),
        _ => Err(format!(
            "invalid --kind {}: expected sender or mcp",
            quote(kind.as_bytes())
        )),
    }
}

fn validate_revoke(all: bool, positionals: &[String]) -> Result<Option<String>, &'static str> {
    if all {
        if !positionals.is_empty() {
            return Err("client revoke: pass either <id|name> or --all, not both");
        }
        return Ok(None);
    }
    match positionals {
        [target] => Ok(Some(target.clone())),
        [] => Err("client revoke: pass <id|name> or --all"),
        _ => Err(
            "usage: attn client revoke <id|name>|--all [--profile <name|id>] [--kind <sender|mcp>]",
        ),
    }
}

fn format_client_table(clients: &[PairedSender]) -> String {
    let mut table = String::from("NAME\tKIND\tID\tCREATED\tLAST USED\n");
    for entry in clients {
        let kind = entry
            .kind
            .as_ref()
            .filter(|value| !value.as_str().is_empty())
            .unwrap_or(&ClientKind::Sender);
        let _ = writeln!(
            table,
            "{}\t{}\t{}\t{}\t{}",
            entry.name,
            kind,
            entry.id,
            entry.created_at,
            or_dash(entry.last_used_at.as_deref().unwrap_or(""))
        );
    }
    tabwriter::format(&table)
}

fn pair(run: &mut Run<'_>, args: &[String]) -> Result<(), Stop> {
    const USAGE: &str = "usage: attn client pair --name <name> [--json]";
    let mut flags = FlagSet::new("client pair", &[string_flag("name"), bool_flag("json")]);
    let parsed = parse_flags(run, &mut flags, args);
    let name = flags.string("name").to_string();
    if parsed.is_err() || !flags.args().is_empty() || name.trim().is_empty() {
        return Err(usage(USAGE));
    }
    pair_client(
        run,
        "client pair",
        &name,
        ClientKind::Mcp,
        flags.bool("json"),
    )
}

fn list(run: &mut Run<'_>, args: &[String]) -> Result<(), Stop> {
    const USAGE: &str =
        "usage: attn client ls [--profile <name|id>] [--kind <sender|mcp>] [--json]";
    let mut flags = FlagSet::new(
        "client ls",
        &[
            bool_flag("json"),
            string_flag("profile"),
            string_flag("kind"),
        ],
    );
    let parsed = parse_flags(run, &mut flags, args);
    if parsed.is_err() || !flags.args().is_empty() {
        return Err(usage(USAGE));
    }
    let kind = parse_kind(flags.string("kind"))
        .map_err(|message| usage(&format!("client ls: {message}")))?;
    let profile = flags.string("profile").trim();
    let mut message = SenderListMessage::new();
    message.profile_id = (!profile.is_empty()).then(|| attn_protocol::ProfileRef::new(profile));
    message.kind = kind;
    let reply = client(run)
        .call(&message)
        .map_err(|error| failed(run, "client ls", &error))?;
    if flags.bool("json") {
        let raw = reply
            .raw_field(&["paired_senders"])
            .map_err(|error| failed(run, "client ls", &error))?;
        print_compact_list(raw);
        return Ok(());
    }
    let clients: Vec<PairedSender> = reply
        .value::<Option<Vec<PairedSender>>>("paired_senders")
        .map_err(|error| failed(run, "client ls", &error))?
        .unwrap_or_default();
    if clients.is_empty() {
        print_stdout("No paired clients. Pair one with attn client pair --name <name>.\n");
        return Ok(());
    }
    print_stdout(&format_client_table(&clients));
    Ok(())
}

fn revoke(run: &mut Run<'_>, args: &[String]) -> Result<(), Stop> {
    const USAGE: &str =
        "usage: attn client revoke <id|name>|--all [--profile <name|id>] [--kind <sender|mcp>]";
    let mut flags = FlagSet::new(
        "client revoke",
        &[
            string_flag("profile"),
            string_flag("kind"),
            bool_flag("all"),
        ],
    );
    let positionals = parse_interspersed(run, &mut flags, args).map_err(|_| usage(USAGE))?;
    let all = flags.bool("all");
    let target = validate_revoke(all, &positionals).map_err(usage)?;
    let kind = parse_kind(flags.string("kind"))
        .map_err(|message| usage(&format!("client revoke: {message}")))?;
    let profile = flags.string("profile").trim();
    let mut message = SenderUnpairMessage::new();
    message.sender = target.clone().unwrap_or_default();
    message.all = all.then_some(true);
    message.profile_id = (!profile.is_empty()).then(|| attn_protocol::ProfileRef::new(profile));
    message.kind.clone_from(&kind);
    client(run)
        .send(&message)
        .map_err(|error| failed(run, "client revoke", &error))?;
    if all {
        match kind {
            Some(kind) => print_stdout(&format!("Revoked all paired {kind} clients.\n")),
            None => print_stdout("Revoked all paired clients.\n"),
        }
    } else if let Some(target) = target {
        print_stdout(&format!("Revoked {target}. Its token no longer works.\n"));
    }
    Ok(())
}

fn url(run: &mut Run<'_>, args: &[String]) -> Result<(), Stop> {
    const USAGE: &str = "usage: attn client url [--json]";
    let mut flags = FlagSet::new("client url", &[bool_flag("json")]);
    let parsed = parse_flags(run, &mut flags, args);
    if parsed.is_err() || !flags.args().is_empty() {
        return Err(usage(USAGE));
    }
    let endpoint = home_mcp_url(run, "client url")?;
    if flags.bool("json") {
        if let Ok(compact) = json::encode(&UrlOutput { url: &endpoint }) {
            print_json(&compact);
        }
        return Ok(());
    }
    print_stdout(&format!("{endpoint}\n"));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_kind_accepts_empty_sender_and_mcp() {
        assert_eq!(parse_kind("").unwrap(), None);
        assert_eq!(parse_kind("  ").unwrap(), None);
        assert_eq!(parse_kind("sender").unwrap(), Some(ClientKind::Sender));
        assert_eq!(parse_kind("mcp").unwrap(), Some(ClientKind::Mcp));
        assert!(parse_kind("other").is_err());
    }

    #[test]
    fn validate_revoke_enforces_target_xor_all() {
        assert_eq!(validate_revoke(true, &[]).unwrap(), None);
        assert_eq!(
            validate_revoke(false, &["my-client".to_string()]).unwrap(),
            Some("my-client".to_string())
        );
        assert!(validate_revoke(false, &[]).is_err());
        assert!(validate_revoke(true, &["my-client".to_string()]).is_err());
        assert!(validate_revoke(false, &["a".to_string(), "b".to_string()]).is_err());
    }

    #[test]
    fn mcp_url_formats_loopback_port_and_rejects_invalid_port() {
        assert_eq!(mcp_url("9876").unwrap(), "http://127.0.0.1:9876/v1/mcp");
        assert_eq!(mcp_url(" 4123 ").unwrap(), "http://127.0.0.1:4123/v1/mcp");
        assert!(mcp_url("").is_err());
        assert!(mcp_url("not-a-port").is_err());
        assert!(mcp_url("99999").is_err());
    }

    #[test]
    fn parse_revoke_flags_handles_interspersed_target_and_all() {
        let mut flags = FlagSet::new(
            "client revoke",
            &[
                string_flag("profile"),
                string_flag("kind"),
                bool_flag("all"),
            ],
        );
        let mut run = test_run();
        let args = vec![
            "my-client".to_string(),
            "--kind".to_string(),
            "mcp".to_string(),
            "--profile".to_string(),
            "work".to_string(),
        ];
        let positionals = parse_interspersed(&mut run, &mut flags, &args).unwrap();
        assert_eq!(
            validate_revoke(flags.bool("all"), &positionals).unwrap(),
            Some("my-client".to_string())
        );
        assert_eq!(
            parse_kind(flags.string("kind")).unwrap(),
            Some(ClientKind::Mcp)
        );
        assert_eq!(flags.string("profile"), "work");

        let mut flags_all = FlagSet::new(
            "client revoke",
            &[
                string_flag("profile"),
                string_flag("kind"),
                bool_flag("all"),
            ],
        );
        let all_args = vec!["--all".to_string(), "--kind".to_string(), "mcp".to_string()];
        let all_pos = parse_interspersed(&mut run, &mut flags_all, &all_args).unwrap();
        assert_eq!(
            validate_revoke(flags_all.bool("all"), &all_pos).unwrap(),
            None
        );
        assert!(flags_all.bool("all"));
    }

    #[test]
    fn parse_client_ls_flags_accepts_profile_kind_json() {
        let mut flags = FlagSet::new(
            "client ls",
            &[
                bool_flag("json"),
                string_flag("profile"),
                string_flag("kind"),
            ],
        );
        let mut run = test_run();
        let args = vec![
            "--profile".to_string(),
            "p-123".to_string(),
            "--kind".to_string(),
            "sender".to_string(),
            "--json".to_string(),
        ];
        parse_flags(&mut run, &mut flags, &args).unwrap();
        assert_eq!(flags.args(), [] as [String; 0]);
        assert_eq!(flags.string("profile"), "p-123");
        assert_eq!(
            parse_kind(flags.string("kind")).unwrap(),
            Some(ClientKind::Sender)
        );
        assert!(flags.bool("json"));
    }

    fn test_run() -> Run<'static> {
        let paths = Box::leak(Box::new(crate::instance::Paths::new(&|_| String::new())));
        Run {
            paths,
            terminal: String::new(),
            path: "client".to_string(),
            usage_error: None,
            refusal: None,
            closed_session: None,
        }
    }

    #[test]
    fn format_client_table_defaults_missing_kind_to_sender() {
        let clients = vec![
            PairedSender {
                id: "c-1".to_string(),
                name: "claude-desktop".to_string(),
                kind: Some(ClientKind::Mcp),
                created_at: "2026-12-21T01:00:00Z".to_string(),
                last_used_at: Some("2026-12-21T02:00:00Z".to_string()),
            },
            PairedSender {
                id: "c-2".to_string(),
                name: "legacy-hook".to_string(),
                kind: None,
                created_at: "2026-12-20T01:00:00Z".to_string(),
                last_used_at: None,
            },
        ];
        let table = format_client_table(&clients);
        assert!(table.contains("NAME"));
        assert!(table.contains("KIND"));
        assert!(table.contains("claude-desktop"));
        assert!(table.contains("mcp"));
        assert!(table.contains("legacy-hook"));
        assert!(table.contains("sender"));
        assert!(table.contains('-'));
    }
}
