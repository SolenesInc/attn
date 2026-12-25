use attn_rt::files;
use attn_rt::golang::text::os_error;

use crate::daemon::Daemon;

impl Daemon {
    /// Removes what is on disk of asks that are gone.
    pub async fn cleanup_closed_asks(&self, asks: &[String]) {
        if asks.is_empty() {
            return;
        }
        for ask in asks {
            let folder = self.data_root.join("asks").join(ask);
            let removed = files::run(move |fs| fs.remove_dir_all(folder)).await;
            if let Err(err) = removed
                && err.kind() != std::io::ErrorKind::NotFound
            {
                self.logf(&format!(
                    "asks: removing the images of {ask}: {}",
                    os_error(&err)
                ));
            }
        }
        self.remove_discarded_ask_files(asks).await;
    }
}
