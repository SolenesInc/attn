use std::io::ErrorKind;
use std::path::PathBuf;

use attn_asks::ask;
use attn_documents::notebook;
use attn_foundation::command::HandlerError;
use attn_foundation::who::Actor;
use attn_garden::garden::Seed;
use attn_garden::profiles::Code;
use attn_protocol::{SeedClosedAsk, SeedOpenAsk};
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

    /// No ask can be opened on this daemon yet, so none holds a wait.
    pub async fn refuse_closing_wait_with_held_asks(
        &self,
        _session: &str,
        _seed: &str,
    ) -> Result<(), HandlerError> {
        Ok(())
    }

    /// No ask can be opened on this daemon yet, so none holds a seed.
    pub async fn refuse_release_with_open_asks(
        &self,
        _seed: &str,
        _then: &str,
    ) -> Result<(), HandlerError> {
        Ok(())
    }

    /// Closes the asks about a seed that closes. None can be open yet.
    pub async fn close_seed_asks(&self, _seed: &Seed, _by: Option<&Actor>) -> Vec<SeedClosedAsk> {
        Vec::new()
    }

    /// The open asks about a seed. None can be open yet.
    pub async fn seed_open_asks(&self, _seed: &str) -> Vec<SeedOpenAsk> {
        Vec::new()
    }
}

/// Stands behind the refusal to let go of a seed that an open ask is about.
#[derive(Debug)]
pub struct OpenAsksError;

impl std::fmt::Display for OpenAsksError {
    fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        to.write_str("the seed has open asks")
    }
}

impl std::error::Error for OpenAsksError {}
