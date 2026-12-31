use std::collections::BTreeMap;

use attn_garden::profiles::Pane;
use attn_protocol::TileMethod;
use serde_json::Value;

use attnd_state::agents::agent_tools::AgentTool;

/// A tile with the desktop that it is on. One that shows a session has a pane and no params.
#[derive(Clone, Default)]
pub struct PlacedTile {
    pub profile_id: String,
    pub desktop_id: String,
    pub tile_id: String,
    /// What a person calls the desktop.
    pub desktop: String,
    /// Its id, or its full name when another desktop has a tile with that id.
    pub name: String,
    pub kind: String,
    pub params: String,
    pub pane: Pane,
    pub active: bool,
}

/// A command as a method of the tiles that show what it acts on.
pub struct BuiltInMethod {
    pub tool: AgentTool,
    /// The arguments that the tile fills in, or takes the place of.
    pub filled: Vec<String>,
}

impl BuiltInMethod {
    pub fn name(&self) -> &str {
        let name = &self.tool.def.name;
        name.split_once('_').map_or(name, |(_, name)| name)
    }

    pub fn method(&self) -> TileMethod {
        let def = &self.tool.def;
        let is_filled = |arg: &str| {
            let arg = arg.strip_suffix('?').unwrap_or(arg);
            self.filled.iter().any(|filled| filled == arg)
        };
        let args = def.args.iter().filter(|(arg, _)| !is_filled(arg));
        let args: BTreeMap<String, Value> = args
            .map(|(arg, kind)| (arg.clone(), kind.clone()))
            .collect();
        TileMethod {
            name: self.name().into(),
            effect: attn_protocol::TileMethodEffect::from_wire(self.tool.effect.as_str()),
            summary: Some(def.title.clone()),
            command: Some(def.command.clone()),
            args: (!args.is_empty()).then_some(args),
            result: def.result.clone(),
        }
    }
}
