use tokio::sync::Notify;

#[derive(Default)]
pub struct AgentLimits {
    pub changed: Notify,
}
