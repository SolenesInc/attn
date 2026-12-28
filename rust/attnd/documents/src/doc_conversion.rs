use std::sync::Arc;

use attn_documents::notebook;
use attn_foundation::crashpoint;
use attn_machine::jobs::{EnqueueOptions, Error, Failure, HandlerConfig, encode};
use attn_rt::files;
use attn_rt::files::Fs;

use crate::attndoc_files::{read, remove};
use crate::prelude::*;
use attnd_base::documents::doc_conversion::{Conversion, KIND};
use attnd_base::pausepoints::DOC_CONVERSION_SAVED;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::{Features, Runs};

pub fn register(f: &mut Features) {
    let config = HandlerConfig::default();
    f.job(KIND, Runs::Everywhere, config, |d, _, job| async move {
        d.finish_conversion(job.decode_payload()?).await?;
        Ok(String::new())
    });
}

fn new_file_took_over(fs: &Fs, conversion: &Conversion) -> Result<bool, String> {
    let (old, new) = (read(fs, &conversion.from)?, read(fs, &conversion.to)?);
    let (Some(old), Some(new)) = (&old, &new) else {
        return Ok(old.is_none() && new.is_some());
    };
    let is_unchanged =
        notebook::hash(old) == conversion.from_hash && notebook::hash(new) == conversion.to_hash;
    if is_unchanged {
        remove(fs, &conversion.from)?;
    }
    Ok(is_unchanged)
}

#[methods]
impl Daemon {
    pub async fn save_conversion_before_writing(
        &self,
        conversion: &Conversion,
    ) -> Result<(), String> {
        let options = EnqueueOptions {
            payload: encode(conversion).map_err(|err| err.to_string())?,
            ..EnqueueOptions::default()
        };
        let runner = self.jobs.runner().ok_or(Error::Disabled);
        let runner = runner.map_err(|err| err.to_string())?;
        let saved = runner.enqueue(KIND, options).await;
        saved.map_err(|err| err.to_string())?;
        crashpoint::at(DOC_CONVERSION_SAVED).await;
        Ok(())
    }

    async fn finish_conversion(self: &Arc<Self>, conversion: Conversion) -> Result<(), Failure> {
        let _converting = self.open_documents.converting.lock().await;
        let asked = conversion.clone();
        if !files::outside(move |fs| new_file_took_over(fs, &asked)).await? {
            return Ok(());
        }
        let Conversion {
            profile, from, to, ..
        } = conversion;
        self.follow_conversion(&profile, &from, &to).await?;
        Ok(())
    }

    pub async fn follow_conversion(
        &self,
        profile: &str,
        from: &str,
        to: &str,
    ) -> Result<(), String> {
        let store = self.store.for_profile(profile);
        let forgotten = store.delete_attndoc_sidecar(from).await;
        forgotten.map_err(|err| err.to_string())?;
        let moved = self.move_file_tiles(profile, from, to).await;
        moved.map_err(|err| err.to_string())
    }
}
