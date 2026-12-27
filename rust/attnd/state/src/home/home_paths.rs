/// One push of the list to the apps at a time, and one more when something changed meanwhile.
#[derive(Default)]
pub struct Push {
    pub running: bool,
    pub again: bool,
}
