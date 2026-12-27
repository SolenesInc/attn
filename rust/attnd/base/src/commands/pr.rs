use attn_git::github::{QueryTransport, Variables};
use attn_machine::run::combined_output_of;
use attn_rt::CancelCtx;
use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Merged,
    Closed,
    ChecksFailed,
    ChangesRequested,
    Comment,
    Reply,
    ThreadReopened,
    Ready,
    MonitoringOutage,
    Timeout,
}

#[derive(Debug, PartialEq, Eq)]
pub struct PullRequest {
    pub host: String,
    pub owner: String,
    pub name: String,
    pub number: i64,
}

impl PullRequest {
    pub fn repo(&self) -> String {
        format!("{}/{}", self.owner, self.name)
    }
}

pub struct Gh<'a> {
    pub program: &'a str,
    pub target: &'a PullRequest,
}

impl QueryTransport for Gh<'_> {
    async fn graphql(
        &self,
        ctx: &CancelCtx,
        document: &str,
        variables: Variables,
    ) -> attn_git::Result<Vec<u8>> {
        let mut args: Vec<String> = ["api", "graphql", "-f"].map(String::from).to_vec();
        args.push(format!("query={document}"));
        for name in ["owner", "name", "number", "cursor", "id"] {
            let (flag, value) = match variables.get(name) {
                None => continue,
                Some(Value::String(text)) => ("-f", text.clone()),
                Some(number) => ("-F", number.to_string()),
            };
            args.extend([flag.into(), format!("{name}={value}")]);
        }
        let PullRequest { host, .. } = self.target;
        if !host.is_empty() && host != "github.com" {
            args.extend(["--hostname".into(), host.clone()]);
        }
        let repo = format!("{host}/{}", self.target.repo());
        let mut command = attn_rt::process::command(self.program);
        command.args(args).env("GH_REPO", repo);
        let ran = combined_output_of(ctx, self.program, command).await;
        if ran.ended.is_ok() {
            return Ok(ran.output.into_bytes());
        }
        Err(match ctx.err() {
            Some(ended) => attn_git::Error::ended(ended),
            None => attn_git::Error::new(format!("gh api graphql: {}", ran.output.trim())),
        })
    }
}
