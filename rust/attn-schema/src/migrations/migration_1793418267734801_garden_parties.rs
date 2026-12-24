//! Go's internal/store/migration_1793418267734801_garden_parties.go.

use std::collections::{BTreeMap, HashMap, HashSet};

use attn_foundation::shortid;
use attn_foundation::who::MemberKey;
use attn_markdown::nested::deep;
use attn_rt::clock;
use attn_rt::golang::{self, quote, text::to_lower};
use rusqlite::{Connection, params};

use crate::documents::table_name;
use crate::error::{Context, Error, Result};
use crate::go_json::{self, Target};
use crate::scan::{self, Text, trim_space};

pub(super) fn apply(tx: &Connection) -> Result<()> {
    let names = read_names(tx)?;
    let tables = garden_tables(tx)?;
    let notes = tables.get("notes");
    let mut seed_profiles = HashMap::new();
    if let Some(table) = tables.get("seeds") {
        migrate_seeds(tx, table, notes, &names, &mut seed_profiles)?;
    }
    let profile_of = |seed: &str| seed_profiles.get(seed).cloned().unwrap_or_default();
    if let Some(table) = notes {
        rewrite_documents(tx, table, |body| {
            if body
                .as_ref()
                .is_some_and(|body| body.contains_key("author"))
            {
                return Ok(false);
            }
            let body = assignable(body)?;
            let profile: String = profile_of(&text(body, "seed"));
            let author = names.actor(
                profile.as_bytes(),
                &text(body, "author_member"),
                &text(body, "author_session"),
            );
            body.insert("author".to_string(), Value::of(author));
            body.remove("author_member");
            body.remove("author_session");
            Ok(true)
        })?;
    }
    if let Some(table) = tables.get("dispatches") {
        rewrite_documents(tx, table, |body| {
            let Some(body) = body else {
                return Ok(false);
            };
            let has_member = body.contains_key("dispatcher_member");
            if !has_member && !body.contains_key("dispatcher_session") {
                return Ok(false);
            }
            let member = text(body, "dispatcher_member");
            let session = text(body, "dispatcher_session");
            body.remove("dispatcher_member");
            body.remove("dispatcher_session");
            if member.is_empty() && session.is_empty() {
                return Ok(true);
            }
            let mut profile = profile_of(&text(body, "crown")).into_bytes();
            if profile.is_empty() {
                profile = names.session_profile(session.as_bytes());
            }
            let dispatcher = names.actor(&profile, &member, &session);
            body.insert("dispatcher".to_string(), Value::of(dispatcher));
            Ok(true)
        })?;
    }
    migrate_handovers(tx, &names)
}

#[derive(Default)]
struct Names {
    members: HashMap<(Vec<u8>, Vec<u8>), String>,
    member_of_session: HashMap<Vec<u8>, String>,
    session_profiles: HashMap<Vec<u8>, Text>,
}

fn read_names(tx: &Connection) -> Result<Names> {
    let mut names = Names::default();
    {
        let mut statement = tx.prepare(r"SELECT member_key, profile_id, name FROM crew_members")?;
        let mut rows = statement.query([])?;
        while let Ok(Some(row)) = rows.next() {
            let (key, profile, name) = (
                scan::text(row, 0)?,
                scan::text(row, 1)?,
                scan::text(row, 2)?,
            );
            let Ok(key) = MemberKey::parse(&key.lossy()) else {
                continue;
            };
            let key = key.as_str().to_string();
            names
                .members
                .insert((profile.0.clone(), key.clone().into_bytes()), key.clone());
            let name = to_lower(golang::tolerant_text(&name.0).trim());
            if !name.is_empty() {
                names.members.insert((profile.0, name.into_bytes()), key);
            }
        }
    }
    let mut statement = tx.prepare(r"SELECT id, profile_id, member_key FROM sessions")?;
    let mut rows = statement.query([])?;
    while let Some(row) = rows.next()? {
        let (id, profile, key) = (
            scan::text(row, 0)?,
            scan::text(row, 1)?,
            scan::text(row, 2)?,
        );
        if let Ok(key) = MemberKey::parse(&key.lossy()) {
            names
                .member_of_session
                .insert(id.0.clone(), key.as_str().to_string());
        }
        names.session_profiles.insert(id.0, profile);
    }
    Ok(names)
}

impl Names {
    fn session_profile(&self, session: &[u8]) -> Vec<u8> {
        let profile = self.session_profiles.get(session);
        profile.map(|profile| profile.0.clone()).unwrap_or_default()
    }

    fn member(&self, profile: &[u8], text: &str) -> Option<&str> {
        let name = to_lower(text.trim()).into_bytes();
        self.members
            .get(&(profile.to_vec(), name))
            .map(String::as_str)
    }

    /// The bytes of the id stay as they are, which a column takes and a document cannot.
    fn session_party(&self, id: &[u8]) -> Vec<u8> {
        match self.member_of_session.get(id) {
            Some(key) => format!("member:{key}").into_bytes(),
            None => [b"session:".as_slice(), id].concat(),
        }
    }

    fn actor(&self, profile: &[u8], member: &str, session: &str) -> String {
        if let Some(key) = self.member(profile, member) {
            return format!("member:{key}");
        }
        if member.trim() == "attn" {
            return "attn".to_string();
        }
        match session.trim() {
            "" => "user".to_string(),
            session => {
                String::from_utf8_lossy(&self.session_party(session.as_bytes())).into_owned()
            }
        }
    }

    fn tender(&self, profile: &[u8], member: &str, session: &[u8]) -> (Option<Vec<u8>>, bool) {
        if let Some(key) = self.member(profile, member) {
            return (Some(format!("member:{key}").into_bytes()), false);
        }
        if !member.trim().is_empty() {
            return (None, true);
        }
        let session = trim_space(session);
        let party = (!session.is_empty()).then(|| self.session_party(session));
        (party, false)
    }
}

fn garden_tables(tx: &Connection) -> Result<BTreeMap<String, String>> {
    let mut statement = tx.prepare(
        r"SELECT collection, id FROM document_collections WHERE namespace = 'core/garden'",
    )?;
    let mut rows = statement.query([])?;
    let mut tables = BTreeMap::new();
    while let Some(row) = rows.next()? {
        let collection = scan::text(row, 0)?.into_string();
        tables.insert(collection, table_name(scan::int(row, 1)?));
    }
    Ok(tables)
}

enum Value {
    Written(Vec<u8>),
    Text(String),
    Object(Object),
}

type Object = BTreeMap<String, Value>;

impl Value {
    fn of(text: impl Into<String>) -> Value {
        Value::Text(text.into())
    }

    fn read(at: &Target, json: &[u8]) -> Result<Value> {
        deep(|| {
            Ok(match json.first() {
                Some(b'{') => Value::Object(object(at, json)?.unwrap_or_default()),
                Some(b'"') => Value::Text(at.string(json)?.unwrap_or_default()),
                _ => Value::Written(at.rewritten(json)?),
            })
        })
    }

    fn write(&self) -> Vec<u8> {
        deep(|| match self {
            Value::Written(written) => written.clone(),
            Value::Text(text) => go_json::write_string(text).into_bytes(),
            Value::Object(fields) => write(fields),
        })
    }

    fn object(&mut self) -> Option<&mut Object> {
        match self {
            Value::Object(fields) => Some(fields),
            _ => None,
        }
    }
}

fn object(at: &Target, json: &[u8]) -> Result<Option<Object>> {
    let Some(members) = at.object(json, "map[string]interface {}")? else {
        return Ok(None);
    };
    let mut fields = Object::new();
    for (name, value) in members {
        let value = Value::read(&at.at(&name), value)?;
        fields.insert(name, value);
    }
    Ok(Some(fields))
}

fn write(fields: &Object) -> Vec<u8> {
    let written: BTreeMap<String, Vec<u8>> = fields
        .iter()
        .map(|(name, value)| (name.clone(), value.write()))
        .collect();
    go_json::object(&written)
}

fn assignable(body: &mut Option<Object>) -> Result<&mut Object> {
    body.as_mut()
        .ok_or_else(|| Error::new("assignment to entry in nil map"))
}

fn text(body: &Object, field: &str) -> String {
    match body.get(field) {
        Some(Value::Text(text)) => text.clone(),
        _ => String::new(),
    }
}

fn rewrite_documents(
    tx: &Connection,
    table: &str,
    mut rewrite: impl FnMut(&mut Option<Object>) -> Result<bool>,
) -> Result<()> {
    let mut documents = Vec::new();
    {
        let mut statement = tx.prepare(&format!("SELECT id, body FROM {table}"))?;
        let mut rows = statement.query([])?;
        while let Ok(Some(row)) = rows.next() {
            let body = scan::optional_text(row, 1)?.unwrap_or_default();
            documents.push((scan::text(row, 0)?, body));
        }
    }
    for (id, json) in documents {
        let decoded = go_json::valid(&json.0).and_then(|value| object(&Target::of(""), value));
        let mut body = decoded.context(|| format!("{table} {id}"))?;
        if !rewrite(&mut body)? {
            continue;
        }
        let encoded = body.as_ref().map_or_else(|| b"null".to_vec(), write);
        tx.execute(
            &format!("UPDATE {table} SET body = ? WHERE id = ?"),
            params![encoded, id],
        )?;
    }
    Ok(())
}

fn migrate_seeds(
    tx: &Connection,
    table: &str,
    notes: Option<&String>,
    names: &Names,
    profiles: &mut HashMap<String, String>,
) -> Result<()> {
    let mut automated = HashSet::new();
    {
        let mut statement =
            tx.prepare(r"SELECT DISTINCT seed_id FROM automation_runs WHERE seed_id != ''")?;
        let mut rows = statement.query([])?;
        while let Ok(Some(row)) = rows.next() {
            automated.insert(scan::text(row, 0)?.0);
        }
    }
    let mut claims = Vec::new();
    rewrite_documents(tx, table, |body| {
        let body = assignable(body)?;
        let (id, profile) = (text(body, "id"), text(body, "profile_id"));
        profiles.insert(id.clone(), profile.clone());
        let profile = profile.as_bytes();
        let planter_member = text(body, "planter_member");
        let planter_session = text(body, "planter_session");
        let mut planter = names.actor(profile, &planter_member, &planter_session);
        if planter_member.is_empty()
            && planter_session.is_empty()
            && automated.contains(id.as_bytes())
        {
            planter = "attn".to_string();
        }
        body.insert("planter".to_string(), Value::of(planter));
        let member = text(body, "tender_member");
        match names.tender(profile, &member, text(body, "tender_session").as_bytes()) {
            (Some(tender), _) => {
                let tender = String::from_utf8_lossy(&tender).into_owned();
                body.insert("tender".to_string(), Value::of(tender));
            }
            (None, true) => claims.push((id, member)),
            (None, false) => {}
        }
        for field in [
            "planter_member",
            "planter_session",
            "tender_member",
            "tender_session",
        ] {
            body.remove(field);
        }
        if let Some(condition) = body.get_mut("harvest_when").and_then(Value::object) {
            attribute(
                names,
                profile,
                condition,
                "set_by",
                ["set_by_member", "set_by_session"],
            );
        }
        if let Some(results) = body.get_mut("check_results").and_then(Value::object) {
            for result in results.values_mut().filter_map(Value::object) {
                for kind in ["report", "verdict"] {
                    if let Some(proof) = result.get_mut(kind).and_then(Value::object) {
                        attribute(names, profile, proof, "by", ["by_member", "by_session"]);
                    }
                }
            }
        }
        Ok(true)
    })?;
    let Some((first, _)) = claims.first() else {
        return Ok(());
    };
    let Some(notes) = notes else {
        return Err(Error::new(format!(
            "drop the named claim on {first}: the garden has no notes collection"
        )));
    };
    let stamp = golang::sortable(clock::process().wall());
    for (seed, name) in claims {
        let id = shortid::new("n-");
        let body = format!(
            "attn removed the claim by {}, which names no crew member; named claims are gone. Assign this seed to a crew member with `attn seed tend {seed} --for <name>`.",
            quote(&name)
        );
        let note = [
            ("id", id.as_str()),
            ("seed", &seed),
            ("kind", "note"),
            ("author", "attn"),
            ("body", &body),
        ];
        let note: Object = note
            .into_iter()
            .map(|(field, value)| (field.to_string(), Value::of(value)))
            .collect();
        tx.execute(
            &format!(
                "INSERT INTO {notes} (id, body, rev, created_at, updated_at) VALUES (?, ?, 1, ?, ?)"
            ),
            params![id, write(&note), stamp, stamp],
        )?;
    }
    Ok(())
}

fn attribute(
    names: &Names,
    profile: &[u8],
    body: &mut Object,
    actor: &str,
    [member, session]: [&str; 2],
) {
    let who = names.actor(profile, &text(body, member), &text(body, session));
    body.insert(actor.to_string(), Value::of(who));
    body.remove(member);
    body.remove(session);
}

fn migrate_handovers(tx: &Connection, names: &Names) -> Result<()> {
    let mut handovers = Vec::new();
    {
        let mut statement = tx.prepare(
            r"SELECT request_id, profile_id, session_id, handover_tender_member, handover_tender_session FROM delegation_operations
		WHERE handover_tender_member != '' OR handover_tender_session != ''",
        )?;
        let mut rows = statement.query([])?;
        while let Ok(Some(row)) = rows.next() {
            let request = scan::text(row, 0)?;
            let mut profile = scan::text(row, 1)?.0;
            let session = scan::text(row, 2)?;
            let member = scan::text(row, 3)?;
            let tender_session = scan::text(row, 4)?;
            if profile.is_empty() {
                profile = names.session_profile(&session.0);
            }
            let member = golang::tolerant_text(&member.0);
            let (tender, _) = names.tender(&profile, &member, &tender_session.0);
            handovers.push((request, Text(tender.unwrap_or_default())));
        }
    }
    for (request, tender) in handovers {
        tx.execute(
            r"UPDATE delegation_operations SET handover_tender = ? WHERE request_id = ?",
            params![tender, request],
        )?;
    }
    Ok(())
}
