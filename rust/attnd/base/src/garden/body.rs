use attnd_macros::methods;
use attnd_state::garden::body::InlineEdits;

#[methods]
impl InlineEdits {
    pub fn close(&self, seed: &str) {
        self.0.lock().remove(seed);
    }
}
