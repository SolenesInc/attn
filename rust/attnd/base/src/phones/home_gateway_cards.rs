use attnd_macros::methods;
use attnd_state::phones::home_gateway_cards::PhoneCards;

#[methods]
impl PhoneCards {
    pub fn watches(&self, module: &str) -> bool {
        self.watched.lock().subjects.contains_key(module)
    }
}
