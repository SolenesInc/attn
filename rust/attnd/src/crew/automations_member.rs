use attn_asks::automation::DefinitionSpec;
use attn_foundation::command::HandlerError;
use attn_foundation::protocol::RefusedError;
use attn_foundation::who::{MemberKey, Party};
use attn_protocol::PartyView;
use attn_protocol::go_values::{CREW_KEY_REF_PREFIX, REFUSAL_NOT_FOUND};
use attn_rt::golang::{self, quote};

use super::automations_definitions::CheckedSpec;
use crate::daemon::Daemon;

pub(super) fn automation_member_key(reference: &str) -> Result<MemberKey, String> {
    let Some(key) = reference.strip_prefix(CREW_KEY_REF_PREFIX) else {
        let reference = quote(reference);
        return Err(format!(
            "automation member {reference} is not a {CREW_KEY_REF_PREFIX}<key> reference"
        ));
    };
    MemberKey::parse(key)
}

impl Daemon {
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
