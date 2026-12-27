use attn_garden::profiles::{Desktop, Profile};
use attn_rt::BoxFuture;
use attn_store::StoreError;

pub type ProfileActionResult = Result<ProfileActionOutcome, StoreError>;

#[derive(Default)]
pub struct ProfileActionOutcome {
    pub profile: Option<Profile>,
    pub desktops: Vec<Desktop>,
    pub pane_id: String,
    pub closed_session_id: String,
    /// Whether the client gets the arrangement ahead of the answer.
    pub arranges: bool,
    /// Tells everybody else, once the client has its answer.
    pub publish: Option<BoxFuture<()>>,
    /// What is left to wait for. The client's next command does not wait for it, and its outcome is the answer.
    pub finish: Option<BoxFuture<ProfileActionResult>>,
}

#[derive(Clone)]
pub struct Asked {
    pub action: String,
    pub request_id: String,
    /// What the client showed when it asked.
    pub profile: String,
}

pub enum Ran {
    Answered(Option<BoxFuture<()>>),
    Unfinished(BoxFuture<ProfileActionResult>),
}

pub async fn publish_after(publish: Option<BoxFuture<()>>) {
    if let Some(publish) = publish {
        publish.await;
    }
}
