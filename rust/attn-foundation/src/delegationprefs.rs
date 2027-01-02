//! The roles that a user delegates work to.

use std::collections::HashSet;

use attn_protocol::{
    BuiltinDelegationRole, DelegationChoice, DelegationFallback, DelegationPreferences,
    DelegationRole, DelegationRolesResult, DelegationSelection, SessionKind,
};
use attn_rt::golang::quote;

mod changes;
pub use changes::{changes, describe_selection};

pub const CONFLICT: &str =
    "delegation preferences changed; reload before saving or choosing a role";

fn is_identifier(id: &str) -> bool {
    let plain = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit();
    id.bytes().next().is_some_and(plain) && id.bytes().all(|b| plain(b) || b"_-".contains(&b))
}

pub fn validate(c: &DelegationPreferences) -> Result<(), String> {
    if c.revision < 0 {
        return Err("revision must not be negative".into());
    }
    let mut ids = HashSet::new();
    for role in &c.roles {
        if !is_identifier(&role.id) || !ids.insert(&role.id) {
            return Err(format!("invalid or duplicate role id {}", quote(&role.id)));
        }
        validate_role(role, c.workflow_skill_enabled)?;
    }
    validate_selection(&c.fallback.selection, false).map_err(|err| format!("fallback: {err}"))
}

fn validate_role(role: &DelegationRole, workflow_skill: bool) -> Result<(), String> {
    let id = quote(&role.id);
    if let Some(builtin) = &role.builtin {
        if matches!(builtin, BuiltinDelegationRole::Unrecognized(_)) {
            return Err(format!(
                "role {id} has unknown built-in {}",
                quote(builtin.as_str())
            ));
        }
        if !workflow_skill {
            return Err(format!(
                "role {id} is an Attn role and needs the attn-workflow skill; install it with attn delegate roles install, or Add Attn roles in Settings > Delegation"
            ));
        }
        let own = [
            &role.name,
            &role.icon,
            &role.description,
            &role.instructions,
        ];
        if own.iter().any(|text| !text.trim().is_empty()) {
            return Err(format!(
                "role {id} copies maintained guidance; save only its built-in reference and choices"
            ));
        }
    } else if role.name.trim().is_empty() {
        return Err(format!("custom role {id} needs a name"));
    }
    let mut choices = HashSet::new();
    for choice in &role.choices {
        let named = quote(&choice.id);
        if !is_identifier(&choice.id) || !choices.insert(&choice.id) {
            return Err(format!(
                "role {id} has an invalid or duplicate choice id {named}"
            ));
        }
        if choice.name.trim().is_empty() {
            return Err(format!("role {id} choice {named} needs a name"));
        }
        validate_selection(&choice.selection, false)
            .map_err(|err| format!("role {id} choice {named}: {err}"))?;
        if choice.id == role.default_choice_id && choice.off == Some(true) {
            return Err(format!(
                "role {id} cannot turn off its default choice {named}; turn the role off, or make another choice the default first"
            ));
        }
    }
    if !choices.contains(&role.default_choice_id) {
        return Err(format!(
            "role {id} needs a default choice that belongs to it"
        ));
    }
    Ok(())
}

/// A selection that is ready names a harness.
pub fn validate_selection(s: &DelegationSelection, ready: bool) -> Result<(), String> {
    if ready && s.harness.is_empty() {
        return Err("choose a harness in Settings > Delegation".into());
    }
    validate_identity(&s.harness, &s.model, &s.effort)
}

pub(crate) fn validate_identity(harness: &str, model: &str, effort: &str) -> Result<(), String> {
    if harness.is_empty() {
        if !model.is_empty() || !effort.is_empty() {
            return Err("model and effort need a harness".into());
        }
        return Ok(());
    }
    if !is_identifier(harness) {
        return Err(format!("invalid harness {}", quote(harness)));
    }
    if [model, effort]
        .iter()
        .any(|value| value.contains([' ', '\t', '\r', '\n', '\0']))
    {
        return Err("model and effort must be exact identifiers without whitespace".into());
    }
    Ok(())
}

#[derive(Clone, Debug, Default)]
pub struct Request {
    pub role: String,
    pub choice: String,
    pub fallback: bool,
    pub revision: Option<i64>,
    pub harness: Option<String>,
    pub kind: Option<SessionKind>,
    pub model: Option<String>,
    pub effort: Option<String>,
}

#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Resolved {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub builtin: Option<BuiltinDelegationRole>,
    pub selection: DelegationSelection,
    pub role_name: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub role_icon: String,
    pub instructions: String,
    pub revision: i64,
}

/// Fails with CONFLICT when the request saw another revision.
pub fn resolve(c: &DelegationPreferences, r: &Request) -> Result<Resolved, String> {
    if !c.enabled {
        return Err("no delegation roles available; configure Settings > Delegation".into());
    }
    if r.revision.is_some_and(|seen| seen != c.revision) {
        return Err(CONFLICT.into());
    }
    if r.role.is_empty() != r.fallback || (r.fallback && !r.choice.is_empty()) {
        return Err("choose one role or the unmatched-work fallback".into());
    }
    let mut out = if r.fallback {
        let DelegationFallback {
            selection,
            instructions,
        } = c.fallback.clone();
        Resolved {
            selection,
            instructions,
            ..Resolved::default()
        }
    } else {
        let (role, choice) = chosen(c, r)?;
        Resolved {
            builtin: role.builtin.clone(),
            selection: choice.selection.clone(),
            role_name: role.name.clone(),
            role_icon: role.icon.clone(),
            instructions: role.instructions.clone(),
            revision: 0,
        }
    };
    out.revision = c.revision;
    apply_overrides(
        &mut out.selection,
        r.harness.as_deref(),
        r.kind.as_ref(),
        r.model.as_deref(),
        r.effort.as_deref(),
    );
    validate_selection(&out.selection, true)?;
    Ok(out)
}

fn chosen<'a>(
    c: &'a DelegationPreferences,
    r: &'a Request,
) -> Result<(&'a DelegationRole, &'a DelegationChoice), String> {
    let mut roles = c.roles.iter();
    let role = roles
        .find(|role| role.id == r.role && role.enabled)
        .ok_or_else(|| {
            format!(
                "role {} is unavailable; run attn delegate roles",
                quote(&r.role)
            )
        })?;
    let id = match &r.choice[..] {
        "" => &role.default_choice_id,
        id => id,
    };
    let mut choices = role.choices.iter();
    let choice = choices.find(|choice| choice.id == id).ok_or_else(|| {
        format!(
            "choice {} does not belong to role {}",
            quote(id),
            quote(&role.id)
        )
    })?;
    if choice.off == Some(true) {
        return Err(format!(
            "choice {} of role {} is turned off. Leave out the choice to use the role's default, or pick another one from attn delegate roles",
            quote(id),
            quote(&role.id)
        ));
    }
    if id != role.default_choice_id && choice.when.trim().is_empty() {
        return Err(format!(
            "choice {} needs a Use when condition in Settings > Delegation",
            quote(id)
        ));
    }
    Ok((role, choice))
}

/// Another harness or kind drops the model and effort, and another model drops the effort.
pub fn apply_overrides(
    s: &mut DelegationSelection,
    harness: Option<&str>,
    kind: Option<&SessionKind>,
    model: Option<&str>,
    effort: Option<&str>,
) {
    let now = match s.kind.as_ref() {
        None => &SessionKind::Terminal,
        Some(kind) if kind.is_empty() => &SessionKind::Terminal,
        Some(kind) => kind,
    };
    if harness.is_some_and(|harness| harness != s.harness) || kind.is_some_and(|kind| kind != now) {
        *s = DelegationSelection {
            harness: harness.unwrap_or(&s.harness).to_string(),
            kind: kind.cloned(),
            ..DelegationSelection::default()
        };
    }
    if let Some(model) = model.filter(|model| *model != s.model) {
        s.model = model.to_string();
        s.effort.clear();
    }
    if let Some(effort) = effort {
        s.effort = effort.to_string();
    }
}

/// The roles, choices and fallback that are turned on and ready to delegate to.
pub fn active(c: &DelegationPreferences) -> DelegationRolesResult {
    let mut out = DelegationRolesResult::default();
    if !c.enabled {
        return out;
    }
    out.revision = c.revision;
    for role in c.roles.iter().filter(|role| role.enabled) {
        let mut ready = role.clone();
        let default = &role.default_choice_id;
        ready.choices.retain(|choice| {
            choice.off != Some(true)
                && validate_selection(&choice.selection, true).is_ok()
                && (choice.id == *default || !choice.when.trim().is_empty())
        });
        if ready.choices.iter().any(|choice| choice.id == *default) {
            out.roles.push(ready);
        }
    }
    if validate_selection(&c.fallback.selection, true).is_ok() {
        out.fallback = Some(c.fallback.clone());
    }
    out
}
