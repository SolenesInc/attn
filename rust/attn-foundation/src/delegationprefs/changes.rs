use std::collections::HashMap;

use attn_protocol::{DelegationChoice, DelegationPreferences, DelegationRole, DelegationSelection};
use attn_rt::golang::quote;

/// What a save changed, one line for each change.
pub fn changes(before: &DelegationPreferences, after: &DelegationPreferences) -> Vec<String> {
    let mut changes = Vec::new();
    if before.enabled != after.enabled {
        changes.push(format!("delegation roles {}", on_off(after.enabled)));
    }
    if before.workflow_skill_enabled != after.workflow_skill_enabled {
        changes.push(format!(
            "attn-workflow skill {}",
            on_off(after.workflow_skill_enabled)
        ));
    }
    let previous = by_id(&before.roles, role_id);
    let current = by_id(&after.roles, role_id);
    for role in &after.roles {
        match previous.get(&role.id[..]) {
            Some(old) => role_changes(old, role, &mut changes),
            None => changes.push(format!(
                "added role {} ({})",
                role.id,
                describe_selection(&default_selection(role))
            )),
        }
    }
    for role in &before.roles {
        if !current.contains_key(&role.id[..]) {
            changes.push(format!("removed role {}", role.id));
        }
    }
    if shared_order(&before.roles, role_id, &current)
        != shared_order(&after.roles, role_id, &previous)
    {
        changes.push("reordered roles".into());
    }
    let (old, new) = (&before.fallback, &after.fallback);
    if !same(&old.selection, &new.selection) {
        changes.push(format!(
            "fallback: {} → {}",
            describe_selection(&old.selection),
            describe_selection(&new.selection)
        ));
    }
    if old.instructions != new.instructions {
        changes.push("fallback: instructions edited".into());
    }
    changes
}

pub fn describe_selection(s: &DelegationSelection) -> String {
    if s.harness.is_empty() {
        return "no model chosen".into();
    }
    let model = match &s.model[..] {
        "" => "default model",
        model => model,
    };
    let mut parts = vec![&s.harness[..], model];
    if !s.effort.is_empty() {
        parts.push(&s.effort);
    }
    parts.join(" ")
}

fn role_changes(before: &DelegationRole, after: &DelegationRole, changes: &mut Vec<String>) {
    let id = &after.id;
    if before.enabled != after.enabled {
        changes.push(format!("{id}: turned {}", on_off(after.enabled)));
    }
    if before.builtin != after.builtin {
        changes.push(match &after.builtin {
            None => format!("{id}: now a custom role"),
            Some(builtin) => format!("{id}: now Attn's maintained {builtin}"),
        });
    }
    if before.name != after.name {
        changes.push(format!("{id}: renamed to {}", quote(&after.name)));
    }
    for (field, old, new) in [
        ("icon", &before.icon, &after.icon),
        ("description", &before.description, &after.description),
        ("instructions", &before.instructions, &after.instructions),
    ] {
        if old != new {
            changes.push(format!("{id}: {field} edited"));
        }
    }
    if before.default_choice_id != after.default_choice_id {
        changes.push(format!("{id}: default is now {}", after.default_choice_id));
    }
    let previous = by_id(&before.choices, choice_id);
    let current = by_id(&after.choices, choice_id);
    for choice in &after.choices {
        let kept_default = [&after.default_choice_id, &before.default_choice_id];
        let label = match kept_default.iter().all(|default| **default == choice.id) {
            true => id.clone(),
            false => format!("{id}/{}", choice.id),
        };
        let Some(old) = previous.get(&choice.id[..]) else {
            changes.push(format!(
                "{id}: added alternative {} ({})",
                choice.id,
                describe_selection(&choice.selection)
            ));
            continue;
        };
        let (was_off, is_off) = (old.off == Some(true), choice.off == Some(true));
        if was_off != is_off {
            changes.push(format!("{label}: turned {}", on_off(!is_off)));
        }
        if !same(&old.selection, &choice.selection) {
            changes.push(format!(
                "{label}: {} → {}",
                describe_selection(&old.selection),
                describe_selection(&choice.selection)
            ));
        }
        if old.name != choice.name {
            changes.push(format!("{label}: renamed to {}", quote(&choice.name)));
        }
        if old.when != choice.when {
            changes.push(format!("{label}: condition edited"));
        }
    }
    for choice in &before.choices {
        if !current.contains_key(&choice.id[..]) {
            changes.push(format!("{id}: removed alternative {}", choice.id));
        }
    }
    if shared_order(&before.choices, choice_id, &current)
        != shared_order(&after.choices, choice_id, &previous)
    {
        changes.push(format!("{id}: reordered alternatives"));
    }
}

fn same(a: &DelegationSelection, b: &DelegationSelection) -> bool {
    (&a.harness, &a.kind, &a.model, &a.effort) == (&b.harness, &b.kind, &b.model, &b.effort)
}

fn default_selection(role: &DelegationRole) -> DelegationSelection {
    let mut choices = role.choices.iter();
    let default = choices.find(|choice| choice.id == role.default_choice_id);
    default.map_or_else(DelegationSelection::default, |choice| {
        choice.selection.clone()
    })
}

fn by_id<T>(items: &[T], id: fn(&T) -> &str) -> HashMap<&str, &T> {
    items.iter().map(|item| (id(item), item)).collect()
}

fn shared_order<'a, T>(
    items: &'a [T],
    id: fn(&T) -> &str,
    keep: &HashMap<&str, &T>,
) -> Vec<&'a str> {
    let ids = items.iter().map(id);
    ids.filter(|id| keep.contains_key(id)).collect()
}

fn role_id(role: &DelegationRole) -> &str {
    &role.id
}

fn choice_id(choice: &DelegationChoice) -> &str {
    &choice.id
}

fn on_off(on: bool) -> &'static str {
    if on { "on" } else { "off" }
}
