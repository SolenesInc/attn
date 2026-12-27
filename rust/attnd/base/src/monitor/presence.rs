use attnd_macros::methods;
use attnd_state::monitor::presence::ClientPresence;

#[methods]
impl ClientPresence {
    pub fn sees_chats(&self) -> bool {
        self.visible
    }
}
