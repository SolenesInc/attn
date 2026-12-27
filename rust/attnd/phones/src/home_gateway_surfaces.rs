//! The surfaces that a phone holds open, sent whole at every change, and what the person does in them.

use std::sync::Arc;

use attn_foundation::command::HandlerError;
use attn_foundation::setting::{MODULES_ENABLED, SURFACES_ENABLED};
use attn_links::homegateway::*;
use attn_markdown::json::Value;
use attn_modules::surface::Surface;
use serde::Serialize;
use serde_json::value::RawValue;

use crate::prelude::*;
use attnd_base::asks::reading::some_text;
use attnd_base::desktops_files::file_copies::LinkedFile;
use attnd_base::modules::module_data::raw;
use attnd_base::modules::module_source::refused_module;
use attnd_base::modules::surface_session::SurfaceAction;
use attnd_base::phones::home_gateway_commands::{NOTHING, frame_of, surface_action_unread};
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;
use attnd_state::phones::home_gateway::PhoneConn;
use attnd_state::phones::home_gateway_surfaces::SurfaceResult;

// A board of 400 cards is 379 KB in 3,605 nodes, and a table of 1,000 rows is 97 KB. The phone draws the first 25 of
// each list, in 0.9 s and 0.6 s on an iPhone 17 Pro Simulator and 1.7 s and 0.5 s on an Android emulator (s-4y6yrg).
const MAX_PHONE_SURFACE_BYTES: usize = 4 << 20;

/// `HomeGatewaySurfaceChanged` of an open surface, with its nodes as they are kept.
#[derive(Serialize)]
struct SurfaceShown<'a> {
    event: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    nodes: Option<Box<RawValue>>,
    surface: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    title: Option<String>,
}

pub fn register(f: &mut Features) {
    f.gateway("surface_open", NOTHING, |_, conn, asked| async move {
        let asked: HomeGatewaySurfaceOpen = asked;
        conn.surfaces.hold(&asked.surface);
        conn.surfaces.note_changed(&asked.surface);
        Ok(())
    });
    f.gateway("surface_close", NOTHING, |_, conn, asked| async move {
        let asked: HomeGatewaySurfaceClose = asked;
        conn.surfaces.release(&asked.surface);
        Ok(())
    });
    f.gateway(
        "surface_action",
        surface_action_unread,
        |d, conn, asked| async move {
            let life = d.life.clone();
            life.go("homeGatewaySurfaceAction", async move {
                let result = d.home_gateway_surface_action(&conn, asked).await;
                let _ = conn.surface_results.send(result);
            });
            Ok(())
        },
    );
}

#[methods]
impl Daemon {
    fn phone_surface_frame(&self, conn: &PhoneConn, id: &str) -> Result<Vec<u8>, String> {
        let changed = HomeGatewaySurfaceChanged {
            surface: id.into(),
            ..HomeGatewaySurfaceChanged::new()
        };
        if !self.on(&SURFACES_ENABLED) {
            return frame_of(&HomeGatewaySurfaceChanged {
                off: Some(true),
                ..changed
            });
        }
        let Ok((title, nodes)) = self.shown_surface(&conn.phone.profile_id, id) else {
            conn.surfaces.release(id);
            return frame_of(&HomeGatewaySurfaceChanged {
                closed: Some(true),
                ..changed
            });
        };
        let has_nodes = !nodes.is_empty();
        let frame = frame_of(&SurfaceShown {
            event: changed.event.clone(),
            nodes: raw(&Value::Object(nodes)).filter(|_| has_nodes),
            surface: id,
            title: some_text(&title),
        })?;
        if frame.len() <= MAX_PHONE_SURFACE_BYTES {
            return Ok(frame);
        }
        frame_of(&HomeGatewaySurfaceChanged {
            too_large_bytes: Some(frame.len() as i64),
            ..changed
        })
    }

    pub async fn home_gateway_send_surface_changes(&self, conn: &PhoneConn) -> Result<(), String> {
        for id in conn.surfaces.take_changed() {
            let frame = self.phone_surface_frame(conn, &id)?;
            conn.send_frame(&frame).await?;
        }
        Ok(())
    }

    async fn home_gateway_surface_action(
        self: &Arc<Self>,
        conn: &PhoneConn,
        asked: HomeGatewaySurfaceAction,
    ) -> SurfaceResult {
        let ran: Result<_, HandlerError> = self
            .run_surface_action(SurfaceAction {
                profile: conn.phone.profile_id.clone(),
                surface: asked.surface,
                node: asked.node_id,
                action: asked.action,
                run_id: asked.run_id,
                args: asked.args.into_iter().collect(),
                agent: None,
            })
            .await;
        let mut result = SurfaceResult {
            request_id: asked.request_id,
            ..SurfaceResult::new()
        };
        match ran {
            Ok(ran) => {
                result.outcome = Some(ran.outcome.into());
                result.reason = some_text(&ran.reason);
            }
            Err(err) => result.error = Some(err.to_string()),
        }
        result
    }

    /// Sends what the action changed before its outcome.
    pub async fn home_gateway_send_surface_changes_then_result(
        &self,
        conn: &PhoneConn,
        result: &SurfaceResult,
    ) -> Result<(), String> {
        self.home_gateway_send_surface_changes(conn).await?;
        conn.send(result).await
    }

    pub fn surface_shows_file(
        &self,
        profile: &str,
        id: &str,
        target: &str,
    ) -> Result<LinkedFile, HandlerError> {
        if !self.on(&SURFACES_ENABLED) {
            return Err(SURFACES_ENABLED.refusal().into());
        }
        let (host, shown) = self.surface_files(profile, id)?;
        file_of(&shown, host, target)
    }

    pub async fn module_shows_file(
        self: &Arc<Self>,
        profile: &str,
        module: &str,
        data: &str,
        target: &str,
    ) -> Result<LinkedFile, HandlerError> {
        if !self.on(&MODULES_ENABLED) {
            return Err(MODULES_ENABLED.refusal().into());
        }
        let source = self.running_module(profile, module).await?;
        let (profile, data) = (profile.to_owned(), data.to_owned());
        let shown = self.with_module_data(move |d, fs, trees| {
            let tree = trees.tree(d, fs, &profile, &source.manifest)?;
            let nodes = tree.0.get(&data).and_then(|kept| kept.get("nodes"));
            let shown = Surface::load(nodes);
            Ok(shown.files().into_iter().map(Into::into).collect())
        });
        let shown: Vec<String> = shown.await.map_err(refused_module)?;
        file_of(&shown, String::new(), target)
    }
}

fn file_of(shown: &[String], host: String, target: &str) -> Result<LinkedFile, HandlerError> {
    if target.is_empty() || !shown.iter().any(|path| path == target) {
        return Err("this surface shows no such file".into());
    }
    Ok(LinkedFile {
        host,
        path: target.into(),
    })
}
