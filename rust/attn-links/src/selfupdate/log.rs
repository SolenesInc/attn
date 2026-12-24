use std::fs::File;
use std::io::Write;
use std::sync::Arc;

use attn_rt::files;
use attn_rt::golang::text::PathError;
use parking_lot::Mutex;

/// The file that tells how an update went.
#[derive(Clone)]
pub struct Log {
    file: Arc<Mutex<File>>,
    path: String,
}

impl Log {
    pub fn new(file: File, path: &str) -> Log {
        Log {
            file: Arc::new(Mutex::new(file)),
            path: path.into(),
        }
    }

    pub(super) async fn write(&self, data: impl Into<Vec<u8>>) -> Result<(), String> {
        let (file, data) = (self.file.clone(), data.into());
        let written = files::run(move |_| file.lock().write_all(&data)).await;
        written.map_err(|err| PathError::new("write", &self.path, err).to_string())
    }
}
