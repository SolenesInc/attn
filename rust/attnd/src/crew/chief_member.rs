use attn_foundation::who::Party;
use attn_garden::crew::Member;

use crate::daemon::Daemon;

impl Daemon {
    async fn chief_member(&self, profile: &str) -> Option<Member> {
        let members = self.crew_members_to_find_chiefs().await.into_iter();
        let mut chiefs = members.filter(|member| member.chief);
        chiefs.find(|chief| chief.profile_id == profile)
    }

    pub(super) async fn crew_members_to_find_chiefs(&self) -> Vec<Member> {
        match self.read_crew_members().await {
            Ok(roster) => roster.members,
            Err(err) => {
                if !super::undeclared(&err) {
                    self.logf(&format!("chief: reading the roster: {err}"));
                }
                Vec::new()
            }
        }
    }

    /// The Chief of a profile, unless it is retired.
    #[expect(
        dead_code,
        reason = "the garden that sends to a Chief is not converted"
    )]
    pub async fn chief_party(&self, profile: &str) -> Option<Party> {
        let chief = self.chief_member(profile).await?;
        chief.key.filter(|_| !chief.retired).map(Party::member)
    }
}
