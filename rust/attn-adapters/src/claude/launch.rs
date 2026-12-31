use attn_foundation::launchenv;
use attn_foundation::setting::TERMINAL_EXECUTABLE;
use attn_harness::Error;
use attn_harness::harness::{AgentTools, Command, LaunchRequest, McpServer, direct_command};
use attn_rt::files;

use super::ClaudeHarness;
use super::cli::{ModSpec, build_args, build_env, generate_hooks_config, prepare_launch};
use super::harness::{CLAUDE_DEFAULT_EXECUTABLE, CLAUDE_EXECUTABLE_ENV_VAR, CLAUDE_ID, facts};

impl ClaudeHarness {
    pub(super) async fn launch_command(&self, mut req: LaunchRequest) -> Result<Command, Error> {
        let mut configured = String::new();
        let mut executable = explicit_executable(&req);
        if executable.is_empty() {
            let setting = TERMINAL_EXECUTABLE.named(CLAUDE_ID);
            configured = self.host.setting(&setting).await.trim().into();
            executable.clone_from(&configured);
        }
        self.settle_folder_trust(&req).await?;
        let served = self.host.terminal_tools(req.terminal.as_str()).await;
        let tools = served.map(|served| {
            let (served, map) = served.map_at_launch();
            req.guidance.intent_map = map;
            served
        });
        let plugin_mcp = self.host.plugin_mcp_servers();
        let launching = self.link.for_launch(req.terminal.as_str()).await;
        let link = launching.map_err(|err| format!("launch {CLAUDE_ID}: {err}"))?;
        let command = self
            .direct_command(req, &executable, tools.as_ref(), &plugin_mcp, &link)
            .await
            .map_err(|err| format!("prepare {CLAUDE_ID} launch: {err}"))?;
        Ok(Command {
            executable: configured,
            title_signals: facts().signals.titles,
            ..command
        })
    }

    async fn direct_command(
        &self,
        req: LaunchRequest,
        explicit: &str,
        tools: Option<&AgentTools>,
        plugin_mcp: &[McpServer],
        link: &ModSpec,
    ) -> Result<Command, Error> {
        let facts = facts();
        let mut req = req.normalize(&facts);
        req.guidance.agent_tools = tools.is_some();
        prepare_launch(&req)
            .await
            .map_err(|err| format!("prepare {CLAUDE_ID}: {err}"))?;
        let mut hook_settings = String::new();
        if facts.signals.reports_tools {
            let wrapper = files::outside(launchenv::active_attn_executable).await;
            let socket = self.host.daemon_socket();
            hook_settings = generate_hooks_config(&req, socket, &wrapper, tools.is_some());
        }
        let executable = match explicit {
            "" => CLAUDE_DEFAULT_EXECUTABLE,
            explicit => explicit,
        };
        let args = build_args(executable, &req, &hook_settings, tools, plugin_mcp, link);
        let env = build_env(&req, tools, link);
        Ok(direct_command(
            CLAUDE_EXECUTABLE_ENV_VAR,
            explicit,
            &args,
            &env,
        ))
    }
}

fn explicit_executable(req: &LaunchRequest) -> String {
    match req.unattended.is_zero() {
        true => req.executable.clone(),
        false => req.unattended.executable.clone(),
    }
}
