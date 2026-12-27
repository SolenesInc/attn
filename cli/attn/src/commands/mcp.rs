use super::client::home_mcp_url;
use super::send::usage;
use super::support::has_help_flag;
use super::{Run, Stop, USAGE_UNKNOWN_COMMAND, print_stdout};
use attn::go::quote::quote;

const HELP: &str = r"usage: attn mcp connect <claude-code|codex|openclaw>

Print ready-to-paste setup instructions for connecting an external MCP client
to this home daemon's loopback /v1/mcp endpoint. Snippets reference
$ATTN_MCP_TOKEN so bearer tokens stay out of shell history.

Supported apps:
  claude-code   Claude Code CLI
  codex         Codex (~/.codex/config.toml)
  openclaw      OpenClaw CLI
";

pub fn run(run: &mut Run<'_>, args: &[String]) -> Result<(), Stop> {
    if args.is_empty() || has_help_flag(args) {
        print_stdout(HELP);
        return Ok(());
    }
    match args[0].as_str() {
        "connect" => {
            run.path = "mcp connect".to_string();
            connect(run, &args[1..])
        }
        other => {
            run.usage_error = Some(USAGE_UNKNOWN_COMMAND);
            eprint!("mcp: unknown command {}\n{HELP}", quote(other.as_bytes()));
            Err(Stop(2))
        }
    }
}

fn parse_connect_app(args: &[String]) -> Result<&str, String> {
    const USAGE: &str = "usage: attn mcp connect <claude-code|codex|openclaw>";
    let [app] = args else {
        return Err(USAGE.to_string());
    };
    if !matches!(app.as_str(), "claude-code" | "codex" | "openclaw") {
        return Err(format!(
            "mcp connect: unknown app {}; expected claude-code, codex, or openclaw",
            quote(app.as_bytes())
        ));
    }
    Ok(app.as_str())
}

fn connect(run: &mut Run<'_>, args: &[String]) -> Result<(), Stop> {
    if args.is_empty() || has_help_flag(args) {
        print_stdout(HELP);
        return Ok(());
    }
    let app = parse_connect_app(args).map_err(|message| usage(&message))?;
    let endpoint = home_mcp_url(run, "mcp connect")?;
    let output = format_snippet(app, &endpoint).map_err(|message| usage(&message))?;
    print_stdout(&output);
    Ok(())
}

fn format_snippet(app: &str, url: &str) -> Result<String, String> {
    let snippet = match app {
        "claude-code" => format!(
            "MCP URL: {url}\n\n\
             Add attn to Claude Code:\n\
             claude mcp add --transport http attn {url} --header \"Authorization: Bearer $ATTN_MCP_TOKEN\"\n"
        ),
        "codex" => format!(
            "MCP URL: {url}\n\n\
             Add to ~/.codex/config.toml:\n\
             [mcp_servers.attn]\n\
             url = \"{url}\"\n\
             bearer_token_env_var = \"ATTN_MCP_TOKEN\"\n"
        ),
        "openclaw" => format!(
            "MCP URL: {url}\n\n\
             Add attn to OpenClaw:\n\
             openclaw mcp add attn --url {url} --transport streamable-http\n\n\
             Configure the Authorization header as: Bearer $ATTN_MCP_TOKEN\n"
        ),
        other => {
            return Err(format!(
                "mcp connect: unknown app {}; expected claude-code, codex, or openclaw",
                quote(other.as_bytes())
            ));
        }
    };
    Ok(format!(
        "{snippet}\n\
         Before connecting:\n\
         1. attn settings set external_mcp_enabled true\n\
         2. attn client pair --name {app}\n\
            Export the printed token as ATTN_MCP_TOKEN (never pass a live token on the command line).\n"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_connect_app_accepts_supported_apps_only() {
        assert_eq!(
            parse_connect_app(&["claude-code".to_string()]).unwrap(),
            "claude-code"
        );
        assert_eq!(parse_connect_app(&["codex".to_string()]).unwrap(), "codex");
        assert_eq!(
            parse_connect_app(&["openclaw".to_string()]).unwrap(),
            "openclaw"
        );
        assert!(parse_connect_app(&[]).is_err());
        assert!(parse_connect_app(&["cursor".to_string()]).is_err());
        assert!(parse_connect_app(&["codex".to_string(), "extra".to_string()]).is_err());
    }

    #[test]
    fn format_snippet_claude_code_uses_env_var_and_setup_steps() {
        let out = format_snippet("claude-code", "http://127.0.0.1:9876/v1/mcp").unwrap();
        assert!(out.contains(
            "claude mcp add --transport http attn http://127.0.0.1:9876/v1/mcp --header \"Authorization: Bearer $ATTN_MCP_TOKEN\""
        ));
        assert!(out.contains("attn settings set external_mcp_enabled true"));
        assert!(out.contains("attn client pair --name claude-code"));
    }

    #[test]
    fn format_snippet_codex_writes_config_toml_section() {
        let out = format_snippet("codex", "http://127.0.0.1:9876/v1/mcp").unwrap();
        assert!(out.contains("[mcp_servers.attn]"));
        assert!(out.contains("url = \"http://127.0.0.1:9876/v1/mcp\""));
        assert!(out.contains("bearer_token_env_var = \"ATTN_MCP_TOKEN\""));
        assert!(out.contains("attn settings set external_mcp_enabled true"));
        assert!(out.contains("attn client pair --name codex"));
    }

    #[test]
    fn format_snippet_openclaw_uses_streamable_http_and_env_var() {
        let out = format_snippet("openclaw", "http://127.0.0.1:9876/v1/mcp").unwrap();
        assert!(out.contains(
            "openclaw mcp add attn --url http://127.0.0.1:9876/v1/mcp --transport streamable-http"
        ));
        assert!(out.contains("$ATTN_MCP_TOKEN"));
        assert!(out.contains("attn settings set external_mcp_enabled true"));
        assert!(out.contains("attn client pair --name openclaw"));
    }

    #[test]
    fn format_snippet_rejects_unknown_app() {
        assert!(format_snippet("unknown", "http://127.0.0.1:9876/v1/mcp").is_err());
    }
}
