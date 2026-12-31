use attn_protocol::{
    DelegationChoice, DelegationPreferences, DelegationRole, DelegationRolesResult,
    DelegationSelection,
};
use attn_rt::golang;

use super::{Values, render_text};

struct RoleSpec {
    id: &'static str,
    name: &'static str,
    icon: &'static str,
}

const ROLE_SPECS: [RoleSpec; 5] = [
    RoleSpec {
        id: "pathfinder",
        name: "Pathfinder",
        icon: "search",
    },
    RoleSpec {
        id: "builder",
        name: "Builder",
        icon: "code",
    },
    RoleSpec {
        id: "reviewer",
        name: "Reviewer",
        icon: "list",
    },
    RoleSpec {
        id: "orchestrator",
        name: "Orchestrator",
        icon: "spark",
    },
    RoleSpec {
        id: "prototyper",
        name: "Prototyper",
        icon: "layers",
    },
];

fn preference_text(event: &str, values: Values) -> String {
    render_text("delegation-preferences", event, values)
}

pub fn delegation_role_templates() -> Vec<DelegationRole> {
    let template = |spec: &RoleSpec| DelegationRole {
        id: spec.id.into(),
        builtin: Some(attn_protocol::BuiltinDelegationRole::from_wire(spec.id)),
        enabled: true,
        default_choice_id: "default".into(),
        choices: vec![DelegationChoice {
            id: "default".into(),
            name: "Default".into(),
            ..DelegationChoice::default()
        }],
        ..DelegationRole::default()
    };
    ROLE_SPECS.iter().map(template).collect()
}

/// The roles with attn's own words for each built-in one.
pub fn expand_delegation_roles(roles: &[DelegationRole]) -> Vec<DelegationRole> {
    let mut expanded = roles.to_vec();
    for role in &mut expanded {
        let mut specs = ROLE_SPECS.iter();
        let Some(spec) = specs.find(|spec| {
            role.builtin
                .as_ref()
                .map(attn_protocol::BuiltinDelegationRole::as_str)
                == Some(spec.id)
        }) else {
            continue;
        };
        role.name = spec.name.into();
        role.icon = spec.icon.into();
        role.description = preference_text(&format!("{}-description", spec.id), &[]);
        role.instructions = preference_text(&format!("{}-instructions", spec.id), &[]);
    }
    expanded
}

pub fn expand_delegation_preferences(config: &DelegationPreferences) -> DelegationPreferences {
    DelegationPreferences {
        roles: expand_delegation_roles(&config.roles),
        ..config.clone()
    }
}

pub fn delegation_routing_guidance() -> String {
    preference_text("guidance", &[])
}

pub fn delegation_roles_text(result: &DelegationRolesResult) -> String {
    if result.roles.is_empty() && result.fallback.is_none() {
        return preference_text("empty", &[]);
    }
    let selection = |value: &DelegationSelection| golang::json(value).unwrap_or_default();
    let mut parts = vec![result.guidance.clone()];
    for role in expand_delegation_roles(&result.roles) {
        let choice = |choice: &DelegationChoice| {
            let (kind, condition) = match choice.id == role.default_choice_id {
                true => ("Default", "When no alternative fits."),
                false => ("Alternative", &choice.when[..]),
            };
            preference_text(
                "choice",
                &[
                    ("kind", kind),
                    ("name", &choice.name),
                    ("id", &choice.id),
                    ("selection", &selection(&choice.selection)),
                    ("condition", condition),
                ],
            )
        };
        let choices: Vec<_> = role.choices.iter().map(choice).collect();
        parts.push(preference_text(
            "role",
            &[
                ("name", &role.name),
                ("id", &role.id),
                ("description", &role.description),
                ("instructions", &role.instructions),
                ("choices", &choices.join("\n")),
            ],
        ));
    }
    if let Some(fallback) = &result.fallback {
        parts.push(preference_text(
            "fallback",
            &[
                ("selection", &selection(&fallback.selection)),
                ("instructions", &fallback.instructions),
            ],
        ));
    }
    parts.join("\n\n")
}

pub fn delegation_execution_guidance(name: &str, instructions: &str) -> String {
    if !name.is_empty() {
        return preference_text(
            "execution",
            &[("name", name), ("instructions", instructions)],
        );
    }
    if instructions.trim().is_empty() {
        return String::new();
    }
    preference_text("fallback-execution", &[("instructions", instructions)])
}

pub fn delegation_opening_with_guidance(task: &str, guidance: &str) -> String {
    preference_text("opening", &[("task", task), ("guidance", guidance)])
}
