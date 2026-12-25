use std::io::ErrorKind;
use std::path::PathBuf;

use attn_asks::ask;
use attn_documents::notebook;
use attn_foundation::command::HandlerError;
use attn_garden::profiles::Code;
use attn_rt::files;
use attn_rt::golang::filepath;
use attn_rt::golang::text::PathError;
use attn_store::{Ask, Kind};

use crate::daemon::Daemon;

impl Daemon {
    /// The ask, when the profile sees it.
    pub async fn ask_shown_to(&self, id: &str, profile: &str) -> Result<Ask, HandlerError> {
        let gone = || format!("ask {id} is gone");
        let stored = match self.store.for_profile(profile).get_ask(id).await {
            Err(err) if err.is(Kind::AskGone) || err.is(Kind::Profile(Code::CrossProfile)) => {
                return Err(gone().into());
            }
            stored => stored?,
        };
        let shown = self.read_ask(stored).await?;
        match shown.shown_in(profile) {
            true => Ok(shown.stored),
            false => Err(gone().into()),
        }
    }

    /// The media type and the file of the copy that an ask holds of an image.
    pub async fn ask_image_copy(
        &self,
        ask: &str,
        image: &str,
    ) -> Result<(&'static str, PathBuf), HandlerError> {
        let mime = ask::image_type(image)
            .ok_or_else(|| format!("{image} is not a supported image type"))?;
        let named = notebook::hash(image.as_bytes()) + &filepath::ext(image).to_lowercase();
        let copy = self.data_root.join("asks").join(ask).join(named);
        let file = copy.clone();
        match files::run(move |fs| fs.metadata(&file)).await {
            Ok(_) => Ok((mime, copy)),
            Err(err) if err.kind() == ErrorKind::NotFound => {
                Err(format!("ask {ask} holds no copy of {image}").into())
            }
            Err(err) => Err(PathError::new("stat", &copy.to_string_lossy(), err).into()),
        }
    }
}
