use attn_asks::automation::{DefinitionSpec, WorkRequest};
use attn_foundation::command::HandlerError;
use attn_foundation::protocol::RefusedError;
use attn_foundation::who::{MemberKey, Party};
use attn_garden::inbox::{AUTOMATION_MESSAGE, Item};
use attn_protocol::PartyView;
use attn_protocol::go_values::{CREW_KEY_REF_PREFIX, REFUSAL_NOT_FOUND};
use attn_rt::golang;
use attn_rt::golang::quote;
use attn_store::AutomationRun;
use attn_transcript::prompts::render_text;

use crate::automations_broadcast::automation_changed;
use crate::automations_definitions::CheckedSpec;
use crate::prelude::*;
use attnd_base::crew::failed;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

pub(super) fn automation_member_key(reference: &str) -> Result<MemberKey, String> {
    let Some(key) = reference.strip_prefix(CREW_KEY_REF_PREFIX) else {
        let reference = quote(reference);
        return Err(format!(
            "automation member {reference} is not a {CREW_KEY_REF_PREFIX}<key> reference"
        ));
    };
    MemberKey::parse(key)
}

#[methods]
impl Daemon {
    pub(super) async fn deliver_automation_message(
        &self,
        run: &AutomationRun,
        request: &WorkRequest,
    ) -> Result<(), HandlerError> {
        let definition = self
            .store
            .for_profile(&run.profile_id)
            .automation_definition(request.definition_id)
            .await?;
        let definition = definition.filter(|definition| definition.enabled);
        let definition =
            definition.ok_or("automation definition is disabled; refusing pending delivery")?;
        let key = automation_member_key(&request.member)?;
        let member = self.crew_member(key.as_str()).await?;
        if member.retired {
            let why = format!(
                "{} is retired, so the message was not delivered",
                member.name
            );
            return Err(why.into());
        }
        let to = Party::member(key).address();
        let input = self.automation_occurrence_input(request).await?;
        let text = render_text(
            "automation",
            "member-message",
            &[
                ("definition", &definition.name),
                ("brief", &request.prompt),
                ("input_path", &input),
            ],
        );
        let item = Item {
            id: format!("automation-run/{}", run.id),
            to: to.clone(),
            kind: AUTOMATION_MESSAGE.into(),
            text,
            hint: definition.name,
            source: definition.id.to_string(),
            key: String::new(),
            notice: None,
        };
        let put = self.store.put_inbox(item, self.clock.wall()).await;
        put.map_err(|err| {
            let what = format!("put the message in {}'s mailbox", member.name);
            failed(&what, err.into())
        })?;
        let now = self.clock.wall();
        self.store
            .mark_automation_run_delivered(&run.id, now, automation_changed(run.definition_id))
            .await?;
        self.announce_committed().await;
        self.kick_inbox(&to);
        Ok(())
    }

    /// Names the member by its key, as it is stored.
    pub(super) async fn address_automation_member(
        &self,
        mut spec: DefinitionSpec,
        profile: &str,
    ) -> Result<CheckedSpec, HandlerError> {
        let Some(member) = self.crew_member_in(profile, &spec.member).await? else {
            let named = quote(&spec.member);
            let why = format!(
                "member: no crew member {named} in this profile; {{attn crew list}} names the members"
            );
            return Err(RefusedError::new(REFUSAL_NOT_FOUND, why).into());
        };
        if member.retired {
            return Err(format!("member: {} is retired", member.name).into());
        }
        let key = member.key.as_ref().map(MemberKey::as_str);
        spec.member = format!("{CREW_KEY_REF_PREFIX}{}", key.unwrap_or_default());
        let canonical = golang::json(&spec)?;
        Ok(CheckedSpec { spec, canonical })
    }

    pub(super) async fn automation_member_view(&self, reference: &str) -> Option<PartyView> {
        if reference.is_empty() {
            return None;
        }
        match automation_member_key(reference) {
            Ok(key) => Some(self.parties_now().await.view(&Party::member(key))),
            Err(err) => {
                self.logf(&err);
                None
            }
        }
    }
}
