use std::time::SystemTime;

use attn_protocol::AppPerformance;
use parking_lot::Mutex;

use crate::daemon::app_requests::AppRequests;
use crate::home::analytics_ship::Upload;

/// What the daemon keeps of its usage analytics.
#[derive(Default)]
pub struct Analytics {
    pub on_since: Mutex<Option<SystemTime>>,
    pub app: Mutex<AppIdentity>,
    pub performance: AppRequests<Option<AppPerformance>>,
    pub upload: Upload,
}

/// The app that said hello last.
#[derive(Clone, Default)]
pub struct AppIdentity {
    pub version: String,
    pub channel: String,
}
