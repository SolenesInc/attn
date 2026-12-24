use serde::de::DeserializeOwned;
use tokio::sync::oneshot;

use super::Query;
use super::driver::Shared;
use crate::claudesdk::*;

fn decode<T: DeserializeOwned>(raw: Option<Raw>) -> Result<Option<T>, Error> {
    raw.map(|raw| parse::<Option<T>>(raw.get()).map_err(|e| Error::Other(e.to_string())))
        .transpose()
        .map(Option::flatten)
}

fn initialize_result(raw: Option<Raw>) -> InitializeResult {
    InitializeResult { raw }
}

impl Query {
    /// Runs the Query method the SDK names method, such as "setModel", with each argument as its JSON: it starts the
    /// method's row of METHOD_TABLE on the core and returns what the row's result makes of the CLI's answer. The core
    /// answers every call, at the latest once the CLI exits: with Error::Closed at a close, else with the error the
    /// query ends with or Error::Closed when it ends with none, so a call returns by the time the query ends. A call
    /// after the end fails with Error::Closed.
    pub async fn call(&self, name: &str, args: &[Raw]) -> Result<Option<Raw>, Error> {
        let Some(row) = method(name) else {
            return Err(Error::Other(format!(
                "claudesdk: Query has no method {name}"
            )));
        };
        let answered = self.settle(|q, shared, reference| {
            if shared.rest.ended {
                return Err(Error::Closed);
            }
            let mut called = Ok(());
            q.drive(shared, |state, fx| {
                let (state, result) = call_method(state, row, reference, args, fx);
                called = result;
                state
            });
            called
        });
        (row.result)(answered.await?.as_ref())
    }

    /// Issues under the query's lock, then waits for the Resolve that names the same reference. The issue happens
    /// before the returned future is first polled.
    fn settle<Issue>(
        &self,
        issue: Issue,
    ) -> impl Future<Output = Result<Option<Raw>, Error>> + use<Issue>
    where
        Issue: FnOnce(&Query, &mut Shared, &str) -> Result<(), Error>,
    {
        let (answer, answered) = oneshot::channel();
        let issued = {
            let mut shared = self.inner.shared.lock();
            shared.rest.refs += 1;
            let reference = shared.rest.refs.to_string();
            shared.rest.waiting.insert(reference.clone(), answer);
            let issued = issue(self, &mut shared, &reference);
            match &issued {
                Ok(()) => self.inner.issued.send_modify(|calls| *calls += 1),
                Err(_) => drop(shared.rest.waiting.remove(&reference)),
            }
            issued
        };
        async move {
            issued?;
            match answered.await {
                Ok(resolve) => resolve.result,
                Err(_) => Err(Error::Closed),
            }
        }
    }

    /// Ready once a call made after this was asked for has been issued to the core.
    pub fn next_call(&self) -> impl Future<Output = ()> + use<> {
        let mut issued = self.inner.issued.subscribe();
        async move {
            let _ = issued.changed().await;
        }
    }

    async fn read_as(&self, name: &str) -> Result<Option<Raw>, Error> {
        let Some(row) = method(name) else {
            return Err(Error::Other(format!(
                "claudesdk: Query has no method {name}"
            )));
        };
        let answered = self.settle(|q, shared, reference| {
            let mut called = Ok(());
            q.drive(shared, |state, fx| {
                let (state, result) = call_method(state, row, reference, &[], fx);
                called = result;
                state
            });
            called
        });
        (row.result)(answered.await?.as_ref())
    }

    async fn run(&self, name: &str, args: &[Raw]) -> Result<(), Error> {
        self.call(name, args).await.map(drop)
    }

    pub async fn initialization_result(&self) -> Result<InitializeResult, Error> {
        self.read_as("initializationResult")
            .await
            .map(initialize_result)
    }

    pub async fn reinitialize(&self) -> Result<InitializeResult, Error> {
        self.call("reinitialize", &[]).await.map(initialize_result)
    }

    pub async fn account_info(&self) -> Result<Option<AccountInfo>, Error> {
        decode(self.read_as("accountInfo").await?)
    }

    pub async fn supported_commands(&self) -> Result<Vec<SlashCommand>, Error> {
        Ok(decode(self.read_as("supportedCommands").await?)?.unwrap_or_default())
    }

    pub async fn supported_models(&self) -> Result<Vec<ModelInfo>, Error> {
        Ok(decode(self.read_as("supportedModels").await?)?.unwrap_or_default())
    }

    pub async fn supported_agents(&self) -> Result<Vec<AgentInfo>, Error> {
        Ok(decode(self.read_as("supportedAgents").await?)?.unwrap_or_default())
    }

    pub async fn read_file(
        &self,
        path: &str,
        options: ReadFileOptions,
    ) -> Option<ReadFileResponse> {
        let args = [to_raw(path), to_raw(&options)];
        decode(self.call("readFile", &args).await.ok()?).ok()?
    }

    pub async fn usage_experimental_may_change_do_not_rely_on_this_api_yet(
        &self,
        options: UsageOptions,
    ) -> Result<Option<UsageReport>, Error> {
        let name = "usage_EXPERIMENTAL_MAY_CHANGE_DO_NOT_RELY_ON_THIS_API_YET";
        decode(self.call(name, &[to_raw(&options)]).await?)
    }

    pub async fn set_model(&self, model: Option<&str>) -> Result<(), Error> {
        let args: Vec<Raw> = model.map(to_raw).into_iter().collect();
        self.run("setModel", &args).await
    }

    pub async fn set_max_thinking_tokens(
        &self,
        max_thinking_tokens: Null<i64>,
        thinking_display: Null<String>,
    ) -> Result<(), Error> {
        let mut args = vec![to_raw(&max_thinking_tokens)];
        if !thinking_display.is_absent() {
            args.push(to_raw(&thinking_display));
        }
        self.run("setMaxThinkingTokens", &args).await
    }

    pub async fn seed_read_state(&self, path: &str, mtime: i64) -> Result<(), Error> {
        self.run("seedReadState", &[to_raw(path), to_raw(&mtime)])
            .await
    }

    pub async fn settings(&self) -> Result<AppliedSettings, Error> {
        let answered = self.settle(|q, shared, reference| {
            if shared.rest.ended {
                return Err(Error::Closed);
            }
            let event = Event::Call(Call {
                at: q.now(),
                reference: reference.to_string(),
                request: GetSettingsRequest {}.into(),
            });
            q.drive(shared, |state, fx| step(state, event, fx));
            Ok(())
        });
        let answer = answered.await?;
        read_applied_settings(answer.as_ref().map_or("", |a| a.get()))
    }

    pub async fn get_context_usage(
        &self,
        options: GetContextUsageOptions,
    ) -> Result<Option<Raw>, Error> {
        self.call("getContextUsage", &[to_raw(&options)]).await
    }

    pub async fn interrupt(&self, options: InterruptOptions) -> Result<Option<Raw>, Error> {
        self.call("interrupt", &[to_raw(&options)]).await
    }

    pub async fn stop_task(&self, task_id: &str) -> Result<(), Error> {
        self.run("stopTask", &[to_raw(task_id)]).await
    }

    pub async fn background_tasks(&self, tool_use_id: Option<&str>) -> Result<bool, Error> {
        let args: Vec<Raw> = tool_use_id.map(to_raw).into_iter().collect();
        Ok(decode(self.call("backgroundTasks", &args).await?)?.unwrap_or_default())
    }

    pub async fn set_permission_mode(
        &self,
        mode: &str,
    ) -> Result<Option<SetPermissionModeResponse>, Error> {
        decode(self.call("setPermissionMode", &[to_raw(mode)]).await?)
    }

    pub async fn rewind_files(
        &self,
        user_message_id: &str,
        options: RewindFilesOptions,
    ) -> Result<Option<Raw>, Error> {
        let args = [to_raw(user_message_id), to_raw(&options)];
        self.call("rewindFiles", &args).await
    }

    pub async fn apply_flag_settings(&self, settings: &Raw) -> Result<(), Error> {
        self.run("applyFlagSettings", std::slice::from_ref(settings))
            .await
    }

    pub async fn update_settings(&self, source: &str, settings: &Raw) -> Result<(), Error> {
        self.run("updateSettings", &[to_raw(source), settings.clone()])
            .await
    }

    pub async fn reload_plugins(
        &self,
        options: ReloadPluginsOptions,
    ) -> Result<Option<Raw>, Error> {
        self.call("reloadPlugins", &[to_raw(&options)]).await
    }

    pub async fn reload_skills(&self) -> Result<Option<Raw>, Error> {
        self.call("reloadSkills", &[]).await
    }

    pub async fn reload_output_styles(&self) -> Result<Option<Raw>, Error> {
        self.call("reloadOutputStyles", &[]).await
    }

    pub async fn mcp_server_status(&self) -> Result<Option<Raw>, Error> {
        self.call("mcpServerStatus", &[]).await
    }

    pub async fn read_mcp_resource(
        &self,
        server_name: &str,
        uri: &str,
    ) -> Result<Option<Raw>, Error> {
        self.call("readMcpResource", &[to_raw(server_name), to_raw(uri)])
            .await
    }

    pub async fn toggle_mcp_server(&self, server_name: &str, enabled: bool) -> Result<(), Error> {
        self.run("toggleMcpServer", &[to_raw(server_name), to_raw(&enabled)])
            .await
    }

    pub async fn reconnect_mcp_server(&self, server_name: &str) -> Result<(), Error> {
        self.run("reconnectMcpServer", &[to_raw(server_name)]).await
    }

    pub async fn set_mcp_servers(
        &self,
        servers: &Record<McpServerConfig>,
    ) -> Result<Option<Raw>, Error> {
        self.inner.shared.lock().rest.instances.add(servers);
        self.call("setMcpServers", &[to_raw(servers)]).await
    }

    pub async fn set_mcp_permission_mode_override(
        &self,
        server_name: &str,
        mode: Null<String>,
    ) -> Result<Option<Raw>, Error> {
        let args = [to_raw(server_name), to_raw(&mode)];
        self.call("setMcpPermissionModeOverride", &args).await
    }
}
