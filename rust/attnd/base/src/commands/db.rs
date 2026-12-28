use attn_rt::files::Fs;

pub struct Restored {
    pub live: String,
    /// None for what only moves aside.
    pub from: Option<String>,
    /// The copy beside the live file, once it is made.
    pub staged: Option<String>,
    pub preserved_as: Option<String>,
}

impl Restored {
    pub fn undo(&self, fs: &Fs) {
        if let Some(preserved) = &self.preserved_as {
            for suffix in ["", "-wal", "-shm"] {
                let _ = fs.rename(
                    format!("{preserved}{suffix}"),
                    format!("{}{suffix}", self.live),
                );
            }
        }
        if let Some(staged) = &self.staged {
            let _ = fs.remove_file(staged);
            let _ = fs.remove_dir_all(staged);
        }
    }
}
