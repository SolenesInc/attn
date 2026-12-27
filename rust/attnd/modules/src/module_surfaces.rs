use std::sync::Arc;

use attn_foundation::setting::{MODULES_ENABLED, SURFACES_ENABLED};
use attn_modules::modules::{Change, format_path};
use attn_modules::surface::{Refusal, Surface, catalog};
use attn_modules::{modules, surface};
use attn_rt::gojson::Raw;
use serde::Serialize;
use serde_json::value::RawValue;

use crate::prelude::*;
use attnd_base::modules::module_data::raw;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::modules::module_programs::ProgramProcess;

/// The kinds that this attn draws, none while surfaces are off, so the program falls back for each kind it lacks.
#[derive(Serialize)]
pub(super) struct HelloReply {
    pub hello: i64,
    pub version: i64,
    pub kinds: &'static [&'static str],
}

#[derive(Serialize)]
pub struct Refused<'a> {
    pub refused: SurfaceRefusal<'a>,
}

#[derive(Serialize)]
pub(super) struct SurfaceRefusal<'a> {
    pub surface: &'a str,
    #[serde(flatten)]
    pub refusal: &'a Refusal,
}

#[derive(Serialize)]
struct Got {
    got: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    value: Option<Box<RawValue>>,
    #[serde(skip_serializing_if = "String::is_empty")]
    reason: String,
}

fn refusal(reason: String) -> Vec<Refusal> {
    vec![Refusal {
        reason,
        ..Refusal::default()
    }]
}

#[methods]
impl Daemon {
    fn draws_surfaces(&self) -> bool {
        self.on(&MODULES_ENABLED) && self.on(&SURFACES_ENABLED)
    }

    pub(super) async fn program_hello(&self, p: &Arc<ProgramProcess>) {
        let kinds = match self.draws_surfaces() {
            true => surface::KINDS,
            false => &[],
        };
        let reply = HelloReply {
            hello: 1,
            version: catalog::VERSION,
            kinds,
        };
        if let Err(err) = p.say(&reply).await {
            self.complain(p, &format!("answering hello: {err}")).await;
        }
    }

    /// Applies a program's frame to the surface its module keeps under data: its ops in order, or its whole surface. The
    /// frame applies at the home as one change, and the program hears each op or node it refused.
    pub(super) async fn program_surface(
        self: &Arc<Self>,
        p: &Arc<ProgramProcess>,
        data: String,
        ops: Option<Vec<Raw>>,
        nodes: Raw,
    ) {
        let refused = if !self.draws_surfaces() {
            let key = &SURFACES_ENABLED.key;
            refusal(format!("surfaces are off: the person turns on {key}"))
        } else if ops.is_none() != nodes.is_present() {
            refusal("a surface line gives ops or nodes, not both or neither".into())
        } else {
            self.draw_surface(p, data.clone(), ops, nodes).await
        };
        for refusal in &refused {
            let why = format!("surface {data}: {}", refusal.reason);
            self.complain(p, &why).await;
            let told = Refused {
                refused: SurfaceRefusal {
                    surface: &data,
                    refusal,
                },
            };
            if let Err(err) = p.say(&told).await {
                let why = format!("telling it of a refused op: {err}");
                return self.complain(p, &why).await;
            }
        }
    }

    async fn draw_surface(
        self: &Arc<Self>,
        p: &Arc<ProgramProcess>,
        data: String,
        ops: Option<Vec<Raw>>,
        nodes: Raw,
    ) -> Vec<Refusal> {
        let profile = p.key.profile.clone();
        let drawn = self.program_writes(p, move |d, fs, trees, manifest| {
            if !manifest.surface(&data) {
                let name = &manifest.name;
                let data = attn_rt::golang::quote(&data);
                return refusal(format!("{name} has no screen whose surface is {data}"));
            }
            let mut refused = Vec::new();
            let changed = d.change_module_data(fs, trees, &profile, manifest, |tree| {
                let mut surface = Surface::load(tree.get(&[data.as_str(), "nodes"]));
                refused = match &ops {
                    None => surface.replace(nodes.text().as_bytes()),
                    Some(ops) => {
                        let ops: Vec<&str> = ops.iter().map(Raw::text).collect();
                        surface.apply(&ops)
                    }
                };
                Ok(surface.changes(&data))
            });
            if let Err(err) = changed {
                refused.extend(refusal(err.to_string()));
            }
            refused
        });
        drawn.await.unwrap_or_default()
    }

    /// Answers each get of a program, in the order asked: with the value its module's data holds at the path, with neither
    /// value nor reason when it holds none, or with the reason attn refused, so a program never waits on an answer that does
    /// not come.
    pub(super) async fn program_get(self: &Arc<Self>, p: &Arc<ProgramProcess>, path: Vec<String>) {
        let (profile, asked) = (p.key.profile.clone(), Change::remove(path.clone()));
        let read = self.program_writes(p, move |d, fs, trees, manifest| {
            manifest.check_change(&asked)?;
            let tree = trees.tree(d, fs, &profile, manifest)?;
            Ok::<_, modules::Error>(tree.get(&asked.path).and_then(raw))
        });
        let (value, reason) = match read.await {
            None => (None, "the program is no longer the module's own".into()),
            Some(Err(err)) => (None, err.to_string()),
            Some(Ok(value)) => (value, String::new()),
        };
        if !reason.is_empty() {
            let why = format!("get {}: {reason}", format_path(&path));
            self.complain(p, &why).await;
        }
        let reply = Got {
            got: path,
            value,
            reason,
        };
        if let Err(err) = p.say(&reply).await {
            self.complain(p, &format!("answering get: {err}")).await;
        }
    }
}
