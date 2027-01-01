//! YAML into the catalog's types, as yaml.v3 decodes it with KnownFields on.

use std::collections::BTreeMap;

use attn_rt::yaml::{self, Decoded, Decoder, NodeId, Plain, timestamp};
use serde_json::{Map, Number, Value};

use super::{
    Arg, Command, Effect, Error, FamilyFile, FamilyMap, Flag, Group, MapRow, Reference, Runs,
    ScriptTool, Section, Server, ServerFile, Type, TypesFile,
};

// types.yaml, the deepest file of internal/catalog/content, nests 11 levels (2026-12-24). yaml.v3 allows
// 10,000, which would overflow the stack of a thread that walks the values.
pub(super) const MAX_DEPTH: usize = 128;

pub(super) trait Decode {
    /// Whether the document has a value of the type.
    fn decode(&mut self, from: &mut Decoder, id: NodeId) -> Decoded;
}

trait Element: Decode + Default {
    const LIST: &'static str;
}

pub(super) fn decode(data: &[u8], into: &mut dyn Decode) -> Result<(), String> {
    let text = std::str::from_utf8(data).map_err(|_| "yaml: invalid UTF-8")?;
    let document = yaml::parse(text)?.ok_or("EOF")?;
    yaml::read_to(&document, MAX_DEPTH, |from, root| into.decode(from, root))
}

macro_rules! record {
    ($type:ident, $name:literal, { $($key:literal => $field:ident),+ }) => {
        impl Decode for $type {
            fn decode(&mut self, from: &mut Decoder, id: NodeId) -> Decoded {
                from.structure(id, $name, |from, name, value| {
                    match name {
                        $($key => self.$field.decode(from, value)?,)+
                        _ => return Ok(false),
                    };
                    Ok(true)
                })
            }
        }
    };
}

macro_rules! element {
    ($($type:ty => $list:literal),+) => {$(
        impl Element for $type {
            const LIST: &'static str = $list;
        }
    )+};
}

element!(
    String => "[]string",
    Group => "[]catalog.Group",
    Command => "[]catalog.Command",
    Flag => "[]catalog.Flag",
    Section => "[]catalog.Section",
    MapRow => "[]catalog.MapRow",
    Arg => "[]catalog.Arg",
    Error => "[]catalog.Error",
    Option<Map<String, Value>> => "[]map[string]interface {}",
    Any => "[]interface {}"
);

record!(FamilyFile, "catalog.familyFile", { "groups" => groups, "commands" => commands });
record!(TypesFile, "catalog.typesFile", { "types" => types });
record!(ServerFile, "catalog.serverFile", { "server" => server });
record!(Server, "catalog.Server", {
    "name" => name, "description" => description, "intro" => intro, "leads" => leads, "do" => act,
    "record" => record, "read" => read, "errors" => errors
});
record!(ScriptTool, "catalog.ScriptTool", { "title" => title, "text" => text, "script" => script });
record!(Type, "catalog.Type", {
    "json" => schema, "doc" => doc, "placeholder" => placeholder, "clears" => clears,
    "needs_doc" => needs_doc
});
record!(Group, "catalog.Group", {
    "name" => name, "summary" => summary, "usage" => usage, "doc" => doc, "flags" => flags,
    "sections" => sections, "reference" => reference, "map" => map, "setting" => setting
});
record!(FamilyMap, "catalog.FamilyMap", {
    "setting" => setting, "chat_only" => chat_only, "lead" => lead, "rows" => rows, "notes" => notes
});
record!(MapRow, "catalog.MapRow", {
    "need" => need, "tools" => tools, "references" => references, "guides" => guides,
    "cli_extra" => cli_extra, "cli_note" => cli_note, "setting" => setting
});
record!(Flag, "catalog.Flag", {
    "name" => name, "placeholder" => placeholder, "doc" => doc, "target" => target
});
record!(Section, "catalog.Section", { "title" => title, "text" => text, "commands" => commands });
record!(Reference, "catalog.Reference", { "folder" => folder, "name" => name, "title" => title, "intro" => intro });
record!(Command, "catalog.Command", {
    "name" => name, "summary" => summary, "tool" => tool, "upfront" => upfront, "runs" => runs,
    "grant" => grant, "may_need" => may_need, "doc" => doc, "args" => args, "effect" => effect,
    "external" => external, "clients_only" => clients_only, "needs_session" => needs_session,
    "anyone" => anyone, "caller" => caller,
    "runs_without_daemon" => runs_without_daemon, "result" => result, "returns" => returns,
    "receipt" => receipt, "picture" => picture, "errors" => errors, "examples" => examples,
    "offered" => offered, "reason" => reason, "usage" => usage, "hidden" => hidden, "map" => map,
    "setting" => setting, "bots_only" => bots_only
});
record!(Error, "catalog.Error", { "code" => code, "fix" => fix, "usage" => usage });
record!(Arg, "catalog.Arg", {
    "name" => name, "type" => type_name, "required" => required, "list" => list, "cli" => cli,
    "cli_name" => cli_name, "stdin" => stdin, "file" => file, "piped" => piped,
    "cli_only" => cli_only, "values" => values, "one_of" => one_of, "unless" => unless,
    "maxLength" => max_length, "placeholder" => placeholder, "doc" => doc, "setting" => setting
});

macro_rules! text_types {
    ($($type:ty => $name:literal),+) => {$(
        impl Decode for $type {
            fn decode(&mut self, from: &mut Decoder, id: NodeId) -> Decoded {
                from.plain(id, $name, |found, text| {
                    let given = found != Plain::Null;
                    if given {
                        self.0 = text.into();
                    }
                    Ok(given)
                })
            }
        }
    )+};
}

text_types!(Runs => "catalog.Runs", Effect => "catalog.Effect");

impl Decode for String {
    fn decode(&mut self, from: &mut Decoder, id: NodeId) -> Decoded {
        from.text(id, self)
    }
}

impl Decode for bool {
    fn decode(&mut self, from: &mut Decoder, id: NodeId) -> Decoded {
        let mut flag = None;
        from.flag(id, &mut flag)?;
        *self = flag.unwrap_or(*self);
        Ok(flag.is_some())
    }
}

impl Decode for i64 {
    fn decode(&mut self, from: &mut Decoder, id: NodeId) -> Decoded {
        from.int(id, self)
    }
}

impl<T: Decode + Default> Decode for Option<T> {
    fn decode(&mut self, from: &mut Decoder, id: NodeId) -> Decoded {
        if from.is_null(id) {
            *self = None;
            return from.anything(id);
        }
        self.get_or_insert_default().decode(from, id)
    }
}

impl<T: Element> Decode for Vec<T> {
    fn decode(&mut self, from: &mut Decoder, id: NodeId) -> Decoded {
        self.clear();
        from.items(id, T::LIST, |from, item| {
            let mut element = T::default();
            if element.decode(from, item)? {
                self.push(element);
            }
            Ok(())
        })
    }
}

impl Decode for BTreeMap<String, Type> {
    fn decode(&mut self, from: &mut Decoder, id: NodeId) -> Decoded {
        if from.is_null(id) {
            self.clear();
            return from.anything(id);
        }
        from.pairs(id, "map[string]catalog.Type", |from, name, value| {
            let mut found = Type::default();
            if found.decode(from, value)? || from.is_null(value) && !self.contains_key(name) {
                self.insert(name.to_owned(), found);
            }
            Ok(())
        })
    }
}

impl Decode for BTreeMap<String, String> {
    fn decode(&mut self, from: &mut Decoder, id: NodeId) -> Decoded {
        from.pairs(id, "map[string]string", |from, name, value| {
            let mut found = String::new();
            if found.decode(from, value)? || from.is_null(value) {
                self.insert(name.to_owned(), found);
            }
            Ok(())
        })
    }
}

impl Decode for Map<String, Value> {
    fn decode(&mut self, from: &mut Decoder, id: NodeId) -> Decoded {
        let good = from.pairs(id, "map[string]interface {}", |from, name, value| {
            let mut found = Any::default();
            if found.decode(from, value)? {
                self.insert(name.to_owned(), found.0);
            }
            Ok(())
        })?;
        self.sort_keys();
        Ok(good)
    }
}

/// A value of no given type, as far as JSON holds it.
#[derive(Default)]
struct Any(Value);

impl Decode for Any {
    fn decode(&mut self, from: &mut Decoder, id: NodeId) -> Decoded {
        if from.is_sequence(id) {
            let mut items: Vec<Any> = Vec::new();
            let good = items.decode(from, id)?;
            self.0 = Value::Array(items.into_iter().map(|item| item.0).collect());
            return Ok(good);
        }
        if from.is_mapping(id) {
            if !from.has_text_keys(id) {
                return Err(format!(
                    "yaml: line {}: a map with a key that is not text, which JSON cannot hold",
                    from.line(id)
                ));
            }
            let mut object = Map::new();
            let good = object.decode(from, id)?;
            self.0 = Value::Object(object);
            return Ok(good);
        }
        from.plain(id, "interface {}", |found, text| {
            self.0 = match found {
                Plain::Null => Value::Null,
                Plain::Bool(b) => Value::Bool(b),
                Plain::Int(n) => Value::from(n),
                Plain::Uint(n) => Value::from(n),
                Plain::Float(n) => json_number(n)
                    .ok_or_else(|| format!("yaml: {text} is a number that JSON cannot hold"))?,
                Plain::Timestamp => Value::String(timestamp(&text).unwrap_or(text)),
                Plain::Text => Value::String(text),
            };
            Ok(true)
        })
    }
}

/// A float as Go's JSON writes it: a whole one without a fraction.
fn json_number(n: f64) -> Option<Value> {
    if n.fract() == 0.0 && n.abs() < i64::MAX as f64 {
        return Some(Value::from(n as i64));
    }
    Number::from_f64(n).map(Value::Number)
}
