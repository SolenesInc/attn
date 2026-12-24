use super::opt::Obj;
use super::{Cancel, Effects, Message, State};

pub(super) fn on_control_cancel_request(s: &mut State, m: &Message, to: &mut dyn Effects) {
    let Some(id) = Obj::read(m.raw.get()).and_then(|f| f.checked::<String>("request_id")) else {
        return;
    };
    if s.asking(&id) {
        to.cancel(Cancel { id });
    }
}

impl State {
    pub(super) fn asking(&self, id: &str) -> bool {
        self.d.asks.iter().any(|a| a.id == id)
    }
}
