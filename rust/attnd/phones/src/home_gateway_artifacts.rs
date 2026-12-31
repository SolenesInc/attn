//! The artifacts that a phone reads, and those that it holds open.

use std::fs::OpenOptions;
use std::io::{ErrorKind, Read, Seek, SeekFrom};

use attn_foundation::command::HandlerError;
use attn_foundation::setting::ARTIFACTS_ENABLED;
use attn_links::homegateway::*;
use attn_protocol::ProfileErrorCode;
use attn_rt::files;
use attn_rt::files::Fs;
use attn_store::{Artifact, Kind};
use base64::Engine;
use base64::prelude::BASE64_STANDARD;

use crate::home_gateway_asks::IMAGE_CHUNK_BYTES;
use crate::prelude::*;
use attnd_base::modules::artifacts::{POLICY as ARTIFACT_POLICY, artifact_file};
use attnd_base::phones::home_gateway_commands::{NOTHING, artifact_get_unread};
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;
use attnd_state::phones::home_gateway::PhoneConn;

pub fn register(f: &mut Features) {
    f.gateway(
        "artifact_get",
        artifact_get_unread,
        |d, conn, asked| async move { d.home_gateway_artifact_get(&conn, asked).await },
    );
    f.gateway("artifact_open", NOTHING, |d, conn, asked| async move {
        d.home_gateway_artifact_open(&conn, asked).await
    });
    f.gateway("artifact_close", NOTHING, |_, conn, asked| async move {
        let asked: HomeGatewayArtifactClose = asked;
        conn.artifacts.release(asked.artifact_id.trim());
        Ok(())
    });
}

fn read_chunk(fs: &Fs, file: &str, offset: u64, length: usize) -> std::io::Result<Vec<u8>> {
    let mut opened = fs.open(OpenOptions::new().read(true), file)?;
    opened.seek(SeekFrom::Start(offset))?;
    let mut chunk = vec![0; length];
    opened.read_exact(&mut chunk)?;
    Ok(chunk)
}

#[methods]
impl Daemon {
    async fn phone_artifact(&self, conn: &PhoneConn, id: &str) -> Result<Artifact, HandlerError> {
        if !self.on(&ARTIFACTS_ENABLED) {
            return Err(ARTIFACTS_ENABLED.refusal().into());
        }
        let profile = &conn.phone.profile_id;
        let found = match self.store.for_profile(profile).artifact(id).await {
            Err(err)
                if err.is(Kind::ArtifactNotFound)
                    || err.is(Kind::Profile(ProfileErrorCode::CrossProfile)) =>
            {
                None
            }
            found => Some(found?),
        };
        found
            .filter(|artifact| artifact.profile_id == *profile)
            .ok_or_else(|| format!("no artifact {id}").into())
    }

    async fn home_gateway_artifact_get(
        &self,
        conn: &PhoneConn,
        asked: HomeGatewayArtifactGet,
    ) -> Result<(), String> {
        let (request_id, artifact_id) = (asked.request_id.clone(), asked.artifact_id.clone());
        match self.phone_artifact_chunk(conn, asked).await {
            Ok(chunk) => conn.send(&chunk).await,
            Err(err) => {
                conn.send(&HomeGatewayArtifactError {
                    request_id,
                    artifact_id,
                    message: err.to_string(),
                    ..HomeGatewayArtifactError::new()
                })
                .await
            }
        }
    }

    async fn phone_artifact_chunk(
        &self,
        conn: &PhoneConn,
        asked: HomeGatewayArtifactGet,
    ) -> Result<HomeGatewayArtifactChunk, HandlerError> {
        let artifact = self.phone_artifact(conn, asked.artifact_id.trim()).await?;
        let (name, offset) = (&artifact.name, asked.offset);
        let withdrawn = || format!("artifact {name} was withdrawn");
        if artifact.withdrawn_at.is_some() {
            return Err(withdrawn().into());
        }
        let version = match asked.version {
            None => artifact.latest().ok_or_else(withdrawn)?,
            Some(number) => artifact.version(number).ok_or_else(|| {
                let versions = artifact.versions.len();
                format!("artifact {name} has versions 1 to {versions}")
            })?,
        };
        let (number, size) = (version.version, version.bytes);
        if offset < 0 || offset > size {
            return Err(format!(
                "offset {offset} is outside version {number} of artifact {name}, which holds {size} bytes"
            )
            .into());
        }
        let file = artifact_file(&artifact.id, &version.sha256);
        let length = (size - offset).min(IMAGE_CHUNK_BYTES as i64) as usize;
        let read = files::run(move |fs| {
            read_chunk(fs, &file, offset as u64, length)
                .map_err(|err| (err.kind(), err.to_string()))
        });
        let chunk = match read.await {
            Ok(chunk) => chunk,
            Err((ErrorKind::NotFound, _)) => return Err(withdrawn().into()),
            Err((_, err)) => {
                let (id, phone) = (&artifact.id, &conn.phone.id);
                self.logf(&format!(
                    "Home Gateway: reading version {number} of artifact {id} for phone {phone}: {err}"
                ));
                return Err(format!(
                    "this home could not read version {number} of artifact {name}"
                )
                .into());
            }
        };
        Ok(HomeGatewayArtifactChunk {
            request_id: asked.request_id,
            artifact_id: artifact.id.clone(),
            version: number,
            offset,
            size,
            sha256: version.sha256.clone(),
            width: (version.width != 0).then_some(version.width),
            policy: ARTIFACT_POLICY.into(),
            data_base64: BASE64_STANDARD.encode(chunk),
            ..HomeGatewayArtifactChunk::new()
        })
    }

    async fn phone_artifact_changed(
        &self,
        conn: &PhoneConn,
        id: &str,
    ) -> Option<HomeGatewayArtifactChanged> {
        let artifact = self.phone_artifact(conn, id).await.ok()?;
        Some(HomeGatewayArtifactChanged {
            version: artifact.latest().map_or(0, |latest| latest.version),
            receiver: Some(self.artifact_receiver(&artifact).await.is_some()),
            withdrawn: artifact.withdrawn_at.map(|_| true),
            artifact_id: artifact.id,
            ..HomeGatewayArtifactChanged::new()
        })
    }

    async fn home_gateway_artifact_open(
        &self,
        conn: &PhoneConn,
        asked: HomeGatewayArtifactOpen,
    ) -> Result<(), String> {
        let id = asked.artifact_id.trim();
        conn.artifacts.hold(id);
        let Some(changed) = self.phone_artifact_changed(conn, id).await else {
            conn.artifacts.release(id);
            return Ok(());
        };
        conn.send(&changed).await
    }

    pub async fn home_gateway_send_artifact_changes(&self, conn: &PhoneConn) -> Result<(), String> {
        for id in conn.artifacts.take_changed() {
            if let Some(changed) = self.phone_artifact_changed(conn, &id).await {
                conn.send(&changed).await?;
            }
        }
        Ok(())
    }
}
