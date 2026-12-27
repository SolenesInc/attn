#[derive(Default)]
pub struct Index {
    pub files: Vec<String>,
    pub truncated: bool,
}

impl Index {
    pub fn sorted(mut self) -> Index {
        self.files.sort();
        self
    }
}
