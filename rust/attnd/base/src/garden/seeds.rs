use attnd_macros::methods;
use attnd_state::garden::seeds::GardenSeeds;

#[methods]
impl GardenSeeds {
    pub fn first_unreadable(&self) -> Option<&str> {
        self.unreadable.values().next().map(String::as_str)
    }
}
