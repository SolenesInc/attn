//! What migrations need of Go's internal/layouttree: DecodeLayout, with Go's reading of stored JSON that is not what the
//! layout expects.

use attn_garden::layouttree::{Node, Tab, TileWindow};
use attn_markdown::nested::deep;

use crate::error::{Error, Result};
use crate::go_json::{self, Id, Json, Value};

pub(crate) fn decode_layout(text: &[u8]) -> Result<Node> {
    if attn_rt::golang::tolerant_text(text).trim().is_empty() {
        return Ok(Node::default());
    }
    let json = go_json::unmarshal(text)?;
    let mut reading = Reading {
        json: &json,
        path: Vec::new(),
        mismatch: None,
    };
    let mut node = Node::default();
    reading.node(json.root(), &mut node);
    reading.mismatch.map_or(Ok(node), Err)
}

struct Reading<'a> {
    json: &'a Json<'a>,
    path: Vec<String>,
    mismatch: Option<Error>,
}

impl Reading<'_> {
    fn refuse(&mut self, id: Id, go_type: &str) {
        let found = match self.json.value(id) {
            Value::Number if matches!(go_type, "int" | "float64") => {
                format!("number {}", self.json.raw_text(id))
            }
            _ => self.json.kind(id).to_string(),
        };
        let refused = go_json::type_error(&found, "Node", &self.path, go_type);
        self.mismatch.get_or_insert(refused);
    }

    fn object(
        &mut self,
        id: Id,
        go_type: &str,
        fields: &[&'static str],
        mut read: impl FnMut(&mut Self, &'static str, Id),
    ) {
        match self.json.value(id) {
            Value::Null => {}
            Value::Object(members) => {
                for (name, member) in members {
                    if let Some(field) = go_json::field(name, fields) {
                        self.path.push(name.clone());
                        read(self, field, *member);
                        self.path.pop();
                    }
                }
            }
            _ => self.refuse(id, go_type),
        }
    }

    fn string(&mut self, id: Id, go_type: &str, into: &mut String) {
        match self.json.value(id) {
            Value::Null => {}
            Value::String(text) => into.clone_from(text),
            _ => self.refuse(id, go_type),
        }
    }

    fn boolean(&mut self, id: Id, into: &mut bool) {
        match self.json.value(id) {
            Value::Null => {}
            Value::Bool(value) => *into = *value,
            _ => self.refuse(id, "bool"),
        }
    }

    fn integer(&mut self, id: Id, into: &mut i64) {
        match self.json.value(id) {
            Value::Null => {}
            Value::Number => match self.json.raw_text(id).parse() {
                Ok(value) => *into = value,
                Err(_) => self.refuse(id, "int"),
            },
            _ => self.refuse(id, "int"),
        }
    }

    fn float(&mut self, id: Id, into: &mut f64) {
        match self.json.value(id) {
            Value::Null => {}
            Value::Number => match self.json.raw_text(id).parse::<f64>() {
                Ok(value) if value.is_finite() => *into = value,
                _ => self.refuse(id, "float64"),
            },
            _ => self.refuse(id, "float64"),
        }
    }

    fn slice<T: Default>(
        &mut self,
        id: Id,
        go_type: &str,
        items: &mut Vec<T>,
        read: impl Fn(&mut Self, Id, &mut T),
    ) {
        match self.json.value(id) {
            Value::Null => items.clear(),
            Value::Array(values) => {
                items.resize_with(values.len(), T::default);
                for (at, (&value, item)) in values.iter().zip(items).enumerate() {
                    self.path.push(at.to_string());
                    read(self, value, item);
                    self.path.pop();
                }
            }
            _ => self.refuse(id, go_type),
        }
    }

    fn node(&mut self, id: Id, node: &mut Node) {
        const FIELDS: &[&str] = &[
            "type",
            "pane_id",
            "tile_id",
            "tile_kind",
            "tile_params",
            "tile_session_id",
            "show_requests",
            "tabs",
            "tab_shown",
            "wanted_cols",
            "wanted_area_cols",
            "accordion",
            "window",
            "split_id",
            "direction",
            "ratio",
            "ratio_locked",
            "ratio_mode",
            "children",
        ];
        deep(|| {
            self.object(
                id,
                "layouttree.Node",
                FIELDS,
                |reading, field, value| match field {
                    "type" => reading.string(value, "string", &mut node.kind),
                    "pane_id" => reading.string(value, "string", &mut node.pane_id),
                    "tile_id" => reading.string(value, "string", &mut node.tile_id),
                    "tile_kind" => reading.string(value, "string", &mut node.tile_kind),
                    "tile_params" => reading.string(value, "string", &mut node.tile_params),
                    "tile_session_id" => {
                        let mut session_id = std::mem::take(&mut node.tile_session_id).into_inner();
                        reading.string(value, "protocol.SessionID", &mut session_id);
                        node.tile_session_id = attn_protocol::SessionID::new(session_id);
                    }
                    "show_requests" => reading.integer(value, &mut node.show_requests),
                    "tabs" => reading.slice(value, "[]layouttree.Tab", &mut node.tabs, Self::tab),
                    "tab_shown" => reading.integer(value, &mut node.tab_shown),
                    "wanted_cols" => reading.integer(value, &mut node.wanted_cols),
                    "wanted_area_cols" => reading.integer(value, &mut node.wanted_area_cols),
                    "accordion" => reading.boolean(value, &mut node.accordion),
                    "window" => reading.window(value, &mut node.window),
                    "split_id" => reading.string(value, "string", &mut node.split_id),
                    "direction" => {
                        reading.string(value, "layouttree.Direction", &mut node.direction);
                    }
                    "ratio" => reading.float(value, &mut node.ratio),
                    "ratio_locked" => reading.boolean(value, &mut node.ratio_locked),
                    "ratio_mode" => {
                        reading.string(value, "layouttree.RatioMode", &mut node.ratio_mode);
                    }
                    _ => reading.slice(value, "[]layouttree.Node", &mut node.children, Self::node),
                },
            );
        });
    }

    fn tab(&mut self, id: Id, tab: &mut Tab) {
        let fields = &["id", "url", "title", "name", "pinned"];
        self.object(
            id,
            "layouttree.Tab",
            fields,
            |reading, field, value| match field {
                "id" => reading.string(value, "string", &mut tab.id),
                "url" => reading.string(value, "string", &mut tab.url),
                "title" => reading.string(value, "string", &mut tab.title),
                "name" => reading.string(value, "string", &mut tab.name),
                _ => reading.boolean(value, &mut tab.pinned),
            },
        );
    }

    fn window(&mut self, id: Id, window: &mut Option<TileWindow>) {
        if matches!(self.json.value(id), Value::Null) {
            *window = None;
            return;
        }
        let mut read = window.unwrap_or(TileWindow {
            x: 0.0,
            y: 0.0,
            width: 0.0,
            height: 0.0,
        });
        let fields = &["x", "y", "width", "height"];
        self.object(
            id,
            "layouttree.TileWindow",
            fields,
            |reading, field, value| {
                let into = match field {
                    "x" => &mut read.x,
                    "y" => &mut read.y,
                    "width" => &mut read.width,
                    _ => &mut read.height,
                };
                reading.float(value, into);
            },
        );
        *window = Some(read);
    }
}
