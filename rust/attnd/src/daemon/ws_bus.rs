use std::sync::Arc;

use attn_protocol::BusStatusGetMessage;
use attn_rt::receive::From;
use serde_json::json;

use super::Daemon;

impl Daemon {
    pub async fn bus_status_get(self: Arc<Self>, from: From<Self>, m: BusStatusGetMessage) {
        let request_id = m.request_id.trim();
        if request_id.is_empty() {
            return self.send_command_error(
                &from.client,
                "bus_status_get",
                "bus_status_get is missing a request id",
            );
        }
        let answer = match self.bus.status().await {
            Ok(mut status) => {
                status["event"] = json!("bus_status_result");
                status["request_id"] = json!(request_id);
                status["success"] = json!(true);
                status
            }
            Err(err) => {
                json!({"event": "bus_status_result", "request_id": request_id, "success": false, "error": err.to_string()})
            }
        };
        self.send_to_client(&from.client, &answer);
    }
}
