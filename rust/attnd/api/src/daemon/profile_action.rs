use std::sync::Arc;

use attn_protocol::ProfileErrorCode;
use attn_store::{Kind, StoreError};

use crate::prelude::*;
use attnd_base::daemon::profile_action::{
    Asked, ProfileActionOutcome, ProfileActionResult, Ran, publish_after,
};
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::websocket::WsClient;

#[methods]
impl Daemon {
    pub async fn run_profile_action(
        self: &Arc<Self>,
        client: &Arc<WsClient>,
        action: &str,
        request_id: &str,
        run: impl Future<Output = ProfileActionResult>,
    ) {
        let asked = Asked {
            action: action.into(),
            request_id: request_id.into(),
            profile: client.selected_profile(),
        };
        if request_id.trim().is_empty() {
            let reason = format!("{action} needs a request_id");
            let refusal = StoreError::of(Kind::Profile(ProfileErrorCode::Invalid), reason);
            return self.fail_profile_action(client, asked, &refusal);
        }
        let answering = asked.clone();
        let ran = self.holding_arrangements(client, async {
            match run.await {
                Ok(ProfileActionOutcome {
                    finish: Some(finish),
                    ..
                }) => Ran::Unfinished(finish),
                outcome => {
                    Ran::Answered(self.answer_profile_action(client, answering, outcome).await)
                }
            }
        });
        match ran.await {
            Ran::Answered(publish) => publish_after(publish).await,
            Ran::Unfinished(finish) => {
                let (d, client) = (self.clone(), client.clone());
                let finishing = async move {
                    let outcome = finish.await;
                    let answering = d.answer_profile_action(&client, asked, outcome);
                    let publish = d.holding_arrangements(&client, answering).await;
                    publish_after(publish).await;
                };
                if let Err(refused) = self.life.go_or_hand_back("finishProfileAction", finishing) {
                    refused.await;
                }
            }
        }
    }
}
