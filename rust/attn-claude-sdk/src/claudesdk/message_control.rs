use super::opt::Obj;
use super::{Effects, Message, State};

pub(super) fn on_system_commands_changed(s: &mut State, m: &Message, to: &mut dyn Effects) {
    if let Some(commands) = Obj::read(m.raw.get()).and_then(|f| f.raw("commands").cloned()) {
        s.d.control.commands = Some(commands);
        s.touch();
    }
    s.yield_message(m, to);
}
