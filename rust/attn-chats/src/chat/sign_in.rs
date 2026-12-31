use attn_harness::Error;
use attn_harness::harness::SignInAnswer;
use attn_protocol::{ChatProviderStatus, ChatSignIn, ChatSignInPhase};
use attn_rt::random;

use super::{Harness, millis_of};

const SIGN_IN_FLOW: &str = "sign-in/";
const SIGN_OUT_FLOW: &str = "sign-out/";

/// The name of this machine, as a message to the person names it.
pub fn machine_name() -> String {
    let mut name = [0_u8; 256];
    let named = unsafe { libc::gethostname(name.as_mut_ptr().cast(), name.len()) } == 0;
    let end = name.iter().position(|byte| *byte == 0);
    match end.filter(|end| named && *end > 0) {
        Some(end) => String::from_utf8_lossy(&name[..end]).into_owned(),
        None => "this machine".into(),
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Account {
    pub status: ChatProviderStatus,
    pub label: String,
}

impl Harness {
    pub fn sign_in_with(&self, command: Vec<String>) -> ChatSignIn {
        self.in_terminal(SIGN_IN_FLOW, command)
    }

    pub fn sign_out_with(&self, command: Vec<String>) -> ChatSignIn {
        self.in_terminal(SIGN_OUT_FLOW, command)
    }

    fn in_terminal(&self, kind: &str, command: Vec<String>) -> ChatSignIn {
        ChatSignIn {
            provider: self.def().provider_id().into(),
            flow: format!("{kind}{}", random::hex(8)),
            phase: ChatSignInPhase::Waiting,
            command: Some(command),
            ..ChatSignIn::default()
        }
    }

    async fn forget_weekly_limit(&self) {
        let host = self.host();
        let now = millis_of(host.clock().wall());
        self.weekly_limits().forget(host, self.id(), now).await;
    }

    /// How a sign-in or a sign-out in a terminal ended, by its command and by what the program now says of the account.
    pub async fn terminal_ended(
        &self,
        flow: &str,
        answer: SignInAnswer,
        account: impl Future<Output = Result<Account, Error>> + Send,
    ) -> Result<ChatSignIn, Error> {
        self.off().await?;
        let name = &self.def().harness.display_name;
        let signing_out = flow.starts_with(SIGN_OUT_FLOW);
        let what = if signing_out { "sign-out" } else { "sign-in" };
        let ended = |phase: ChatSignInPhase, message: Option<String>| {
            Ok(ChatSignIn {
                provider: self.def().provider_id().into(),
                flow: flow.into(),
                phase,
                message,
                ..ChatSignIn::default()
            })
        };
        if answer.cancel {
            return ended(ChatSignInPhase::Cancelled, None);
        }
        match answer.exited {
            None => {
                let why = format!("a {what} in a terminal ends with how its command exited");
                return Err(why.into());
            }
            Some(false) => {
                let why = format!("{name}'s {what} ended with an error");
                return ended(ChatSignInPhase::Failed, Some(why));
            }
            Some(true) => {}
        }
        let now = account.await?;
        self.forget_weekly_limit().await;
        if signing_out {
            return match now.status == ChatProviderStatus::Ready {
                true => ended(
                    ChatSignInPhase::Failed,
                    Some(format!("{name} still says you are signed in")),
                ),
                false => ended(ChatSignInPhase::SignedOut, None),
            };
        }
        if now.status == ChatProviderStatus::SignedOut {
            let why = format!("{name} still asks you to sign in");
            return ended(ChatSignInPhase::Failed, Some(why));
        }
        for chat in self.chats().lock().await.values() {
            chat.clear_start_refusal();
        }
        ended(
            ChatSignInPhase::Succeeded,
            Some(now.label).filter(|label| !label.is_empty()),
        )
    }
}
