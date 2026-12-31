use std::sync::Arc;

use attn_garden::profiles;
use attn_protocol::{
    ApprovalRule, ApprovalRuleRevokeMessage, ApprovalRulesKeepMessage, ApprovalRulesKeepResult,
    ApprovalRulesMessage, ChatResultMessage, ProfileErrorCode,
};
use attn_rt::CancelCtx;
use attn_rt::receive::{Denied, From, Holds, PartError, Recovery, Rules, within_profile};

use crate::prelude::*;
use attnd_base::conversations::chat_failure::failure_of;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;

pub fn register(f: &mut Features) {
    f.commands.app(
        Daemon::show_approval_rules,
        Holds,
        within_profile(|_: &Daemon, _, _: &ApprovalRulesMessage| Box::pin(async { Ok(()) })),
        Recovery::Served,
        Rules {
            unlogged: true,
            ..Rules::default()
        },
    );
    f.commands.app(
        Daemon::revoke_approval_rule,
        Holds,
        within_profile(|d: &Daemon, profile, m: &ApprovalRuleRevokeMessage| {
            Box::pin(d.require_approval_rule_in_profile(profile, &m.id))
        }),
        Recovery::Served,
        Rules {
            refuses: Some(|d, client, m, refusal| {
                let refused = Err(refusal.reason().into());
                d.send_to_client(client, &chat_result(&m.request_id, refused));
            }),
            ..Rules::default()
        },
    );
    f.commands.machine(false, Daemon::keep_approval_rules);
}

pub fn chat_result(request: &str, done: Result<Vec<ApprovalRule>, PartError>) -> ChatResultMessage {
    let mut result = ChatResultMessage {
        request_id: request.into(),
        success: done.is_ok(),
        ..ChatResultMessage::new()
    };
    match done {
        Ok(rules) => result.rules = Some(rules).filter(|rules| !rules.is_empty()),
        Err(err) => result.failure = Some(failure_of(&err).wire()),
    }
    result
}

#[methods]
impl Daemon {
    async fn require_approval_rule_in_profile(
        &self,
        selected: &str,
        rule: &str,
    ) -> Result<(), Denied> {
        let rule = rule.trim();
        let owner = match rule {
            "" => None,
            rule => self.store.approval_rule_profile(rule).await.ok().flatten(),
        };
        match owner {
            Some(owner) if !owner.is_empty() && owner != selected => {
                let words = format!("approval rule {rule} belongs to another profile");
                let reason =
                    profiles::Error::new(ProfileErrorCode::CrossProfile, words).to_string();
                Err(Denied {
                    reason,
                    refusal: None,
                })
            }
            _ => Ok(()),
        }
    }

    async fn show_approval_rules(self: Arc<Self>, from: From<Self>, m: ApprovalRulesMessage) {
        let rules = self.client_store(&from.client).approval_rules().await;
        let result = chat_result(&m.request_id, rules.map_err(Into::into));
        self.send_to_client(&from.client, &result);
    }

    async fn revoke_approval_rule(self: Arc<Self>, from: From<Self>, m: ApprovalRuleRevokeMessage) {
        let store = self.client_store(&from.client);
        let revoked = store.revoke_approval_rule(&m.id).await;
        let done = revoked.map(|()| Vec::new()).map_err(Into::into);
        self.send_to_client(&from.client, &chat_result(&m.request_id, done));
    }

    /// Refuses a machine that asks about a session which runs elsewhere. Tells whether another machine asked.
    pub async fn require_origin_runs(
        &self,
        ctx: &CancelCtx,
        session: &str,
    ) -> Result<bool, PartError> {
        let Some(origin) = self.origin_of(ctx) else {
            return Ok(false);
        };
        if self.session_host(session).await != origin.host {
            return Err(format!("session {session} does not run on {}", origin.name).into());
        }
        Ok(true)
    }

    async fn keep_approval_rules(
        self: Arc<Self>,
        ctx: CancelCtx,
        m: ApprovalRulesKeepMessage,
    ) -> Result<ApprovalRulesKeepResult, PartError> {
        self.require_origin_runs(&ctx, m.session_id.as_str())
            .await?;
        let Some(session) = self
            .store
            .across_profiles("reads the session to learn its profile for keeping approval rules")
            .session(m.session_id.as_str())
            .await
        else {
            return Err(format!("session {} is not open", m.session_id).into());
        };
        let (scope, now) = (m.scope.to_string(), self.clock.wall());
        let rules = self
            .store
            .keep_approval_rules(
                session.profile_id.as_str(),
                &m.session_id,
                &scope,
                &m.tool,
                m.patterns,
                now,
            )
            .await?;
        Ok(ApprovalRulesKeepResult { rules })
    }
}
