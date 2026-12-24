use attn_foundation::filetypes;
use attn_rt::CancelCtx;
use bytes::Bytes;
use futures_util::future::BoxFuture;
use futures_util::{StreamExt, stream};
use sha2::{Digest, Sha256};

use super::local::begins_as_text;
use super::{Content, Error, File, Info, check_range};
use crate::notebook::hex;

struct Bundled<L> {
    info: Info,
    load: L,
}

/// A file that attn's own program carries, so loading it waits for nothing.
pub fn open_bundled(
    name: &str,
    load: impl Fn() -> Result<Vec<u8>, String> + Send + Sync + 'static,
) -> Result<impl File, Error> {
    let content = load()?;
    let info = Info {
        name: name.to_owned(),
        media_type: filetypes::media_type(name).to_owned(),
        bytes: content.len() as u64,
        version: version(name, &content),
        text: begins_as_text(&content, content.len() as u64),
        ..Info::default()
    };
    Ok(Bundled { info, load })
}

fn version(name: &str, content: &[u8]) -> String {
    let sum = Sha256::new()
        .chain_update(name)
        .chain_update([0])
        .chain_update(content);
    hex(&sum.finalize())
}

impl<L: Fn() -> Result<Vec<u8>, String> + Send + Sync> File for Bundled<L> {
    fn info(&self) -> &Info {
        &self.info
    }

    fn read<'a>(
        &'a self,
        _ctx: &'a CancelCtx,
        from: u64,
        length: u64,
    ) -> BoxFuture<'a, Result<Content, Error>> {
        Box::pin(async move {
            check_range(&self.info, from, length)?;
            let content = (self.load)()?;
            if version(&self.info.name, &content) != self.info.version {
                return Err(Error::Changed);
            }
            let part = |at: u64| usize::try_from(at).unwrap_or(usize::MAX);
            let asked = Bytes::from(content).slice(part(from)..part(from + length));
            Ok(stream::iter([Ok(asked)]).boxed())
        })
    }
}
