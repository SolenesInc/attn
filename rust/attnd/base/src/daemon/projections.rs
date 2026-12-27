use attnd_state::daemon::websocket::WsClient;

pub struct HoldingArrangements<'a>(pub &'a WsClient);

impl Drop for HoldingArrangements<'_> {
    fn drop(&mut self) {
        self.0.arrangements.lock().held -= 1;
    }
}
