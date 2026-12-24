use std::fs::{File, OpenOptions};
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::sync::Arc;

use attn_foundation::http::Proxies;
use attn_network::http::{client, innermost, status_line, unanswered};
use attn_rt::golang::quote;
use attn_rt::golang::text::PathError;
use attn_rt::{CancelCtx, files};
use reqwest::{Response, StatusCode};

use super::{Binaries, Error, HOST_BINARY};
use crate::disk;

/// How much of a download is written at a time.
const WRITTEN_AT_ONCE: usize = 1 << 20;

pub fn release_url(release_source: &str, version: &str) -> String {
    let (source, version) = (release_source.trim_end_matches('/'), bare(version));
    format!("{source}/v{version}/")
}

pub fn release_page_url(release_source: &str, version: &str) -> String {
    format!("{}/tag/v{}", releases(release_source), bare(version))
}

/// The page of all releases, of the address that their files are under.
pub(crate) fn releases(release_source: &str) -> &str {
    let source = release_source.trim_end_matches('/');
    source.strip_suffix("/download").unwrap_or(source)
}

fn bare(version: &str) -> &str {
    version.strip_prefix('v').unwrap_or(version)
}

pub async fn download_release(
    ctx: &CancelCtx,
    release_source: &str,
    version: &str,
    arch: &str,
    staged: &Binaries,
) -> Result<(), Error> {
    let release = release_url(release_source, version);
    let programs = [
        ("attnd", &staged.attnd),
        ("attn", &staged.attn),
        (HOST_BINARY, &staged.host),
    ];
    for (program, path) in programs {
        download(ctx, &format!("{release}{program}-linux-{arch}"), path).await?;
    }
    Ok(())
}

/// Puts what the address answers in a new file that may run.
pub async fn download(ctx: &CancelCtx, url: &str, output: &str) -> Result<(), Error> {
    let failed = |why: String| Error::from(format!("download {url}: {why}"));
    let ended = |err| Error::from(err).within(&format!("download {url}: Get {}", quote(url)));
    let client = client(Proxies::of_environment()).await.map_err(failed)?;
    let answer = ctx.wait(client.get(url).send()).await.map_err(ended)?;
    let answer = answer.map_err(|err| failed(unanswered("Get", url, &err)))?;
    if answer.status() != StatusCode::OK {
        return Err(failed(status_line(&answer)));
    }
    let path = output.to_string();
    let file = files::run(move |fs| {
        let mut how = OpenOptions::new();
        how.write(true).create_new(true).mode(0o755);
        let made = fs.open(&how, &path);
        made.map_err(|err| PathError::new("open", &path, err).to_string())
    });
    let file = Arc::new(file.await?);
    let received = receive(ctx, answer, &file, output).await;
    let path = output.to_string();
    let closed = files::run(move |_| {
        let file = Arc::into_inner(file).expect("each write has ended");
        disk::close(file, &path)
    });
    let closed = closed.await;
    let received = received.map_err(|err| err.within(&format!("download {url}")))?;
    closed?;
    match received {
        0 => Err(format!("download {url} returned an empty binary").into()),
        _ => Ok(()),
    }
}

async fn receive(
    ctx: &CancelCtx,
    mut answer: Response,
    file: &Arc<File>,
    path: &str,
) -> Result<usize, Error> {
    let mut received = 0;
    loop {
        let mut batch = Vec::new();
        let mut more = true;
        while more && batch.len() < WRITTEN_AT_ONCE {
            match ctx
                .wait(answer.chunk())
                .await?
                .map_err(|err| innermost(&err))?
            {
                Some(chunk) => batch.extend_from_slice(&chunk),
                None => more = false,
            }
        }
        received += batch.len();
        let file = file.clone();
        let written = files::run(move |_| (&*file).write_all(&batch));
        let written = written.await;
        written.map_err(|err| PathError::new("write", path, err).to_string())?;
        if !more {
            return Ok(received);
        }
    }
}
