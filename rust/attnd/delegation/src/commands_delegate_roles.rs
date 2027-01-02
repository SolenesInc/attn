use std::sync::Arc;

use attn_foundation::command::{
    Caller, DelegateRolesAddArgs, DelegateRolesApplyArgs, DelegateRolesArgs, DelegateRolesCopyArgs,
    DelegateRolesDisableArgs, DelegateRolesEnableArgs, DelegateRolesHistoryArgs,
    DelegateRolesInstallArgs, DelegateRolesRmArgs, DelegateRolesRollbackArgs, DelegateRolesSetArgs,
    DelegateRolesShowArgs, HandlerError, Then, as_go_says, refuse, usage,
};
use attn_foundation::delegationprefs;
use attn_foundation::delegationprefs::describe_selection;
use attn_protocol::{
    BuiltinDelegationRole, DelegateRolesChangeResult, DelegateRolesHistoryResult,
    DelegateRolesResult, DelegateRolesShowResult, DelegationChoice, DelegationFallback,
    DelegationPreferences, DelegationPreferencesOrigin,
    DelegationPreferencesRevision as WireRevision, DelegationRole, DelegationSelection,
    SessionKind,
};
use attn_rt::golang::quote;
use attn_rt::{CancelCtx, gojson};
use attn_store::{DelegationPreferencesRevision, Kind, StoreError};
use attn_transcript::prompts::{
    delegation_role_templates, delegation_roles_text, delegation_routing_guidance,
    expand_delegation_preferences, expand_delegation_roles,
};
use serde_json::{Map, Value};

use crate::delegation_preferences::{cli_note, delegation_preferences_changed, wire_revision};
use crate::prelude::*;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;

const DEFAULT_ROLES_HISTORY: i64 = 10;

pub fn register(f: &mut Features) {
    f.catalog_legacy("delegate roles", Daemon::run_delegate_roles);
    f.catalog_legacy("delegate roles show", Daemon::run_delegate_roles_show);
    f.catalog_legacy("delegate roles history", Daemon::run_delegate_roles_history);
    f.catalog_legacy("delegate roles install", Daemon::run_delegate_roles_install);
    f.catalog_legacy("delegate roles apply", Daemon::run_delegate_roles_apply);
    f.catalog_legacy(
        "delegate roles rollback",
        Daemon::run_delegate_roles_rollback,
    );
    f.catalog_legacy("delegate roles add", Daemon::run_delegate_roles_add);
    f.catalog_legacy("delegate roles set", Daemon::run_delegate_roles_set);
    f.catalog_legacy("delegate roles copy", Daemon::run_delegate_roles_copy);
    f.catalog_legacy("delegate roles rm", Daemon::run_delegate_roles_rm);
    f.catalog_legacy("delegate roles enable", Daemon::run_delegate_roles_enable);
    f.catalog_legacy("delegate roles disable", Daemon::run_delegate_roles_disable);
}

type Edited = Result<(), HandlerError>;

#[methods]
impl Daemon {
    async fn run_delegate_roles(
        self: Arc<Self>,
        _: CancelCtx,
        _: Caller,
        args: DelegateRolesArgs,
    ) -> Result<Then, HandlerError> {
        let live = self.store.delegation_preferences().await?;
        let mut active = delegationprefs::active(&expand_delegation_preferences(&live));
        if !active.roles.is_empty() || active.fallback.is_some() {
            active.guidance = delegation_routing_guidance();
        }
        let text = args.render.then(|| delegation_roles_text(&active) + "\n");
        Then::answer(&DelegateRolesResult {
            revision: active.revision,
            roles: active.roles,
            fallback: active.fallback,
            guidance: active.guidance,
            text,
        })
    }

    async fn run_delegate_roles_show(
        self: Arc<Self>,
        _: CancelCtx,
        _: Caller,
        args: DelegateRolesShowArgs,
    ) -> Result<Then, HandlerError> {
        let mut live = self.live_delegation_preferences().await?.config;
        let (role, text) = match &args.role[..] {
            "" => (None, args.render.then(|| table_text(&live))),
            asked => {
                let role = find_role(&mut live, asked)?.clone();
                let role = expand_delegation_roles(&[role]).remove(0);
                let text = args.render.then(|| role_text(&role));
                (Some(role), text)
            }
        };
        Then::answer(&DelegateRolesShowResult {
            enabled: live.enabled,
            revision: live.revision,
            workflow_skill_enabled: live.workflow_skill_enabled,
            roles: live.roles,
            fallback: live.fallback,
            role,
            text,
        })
    }

    async fn run_delegate_roles_history(
        self: Arc<Self>,
        _: CancelCtx,
        _: Caller,
        args: DelegateRolesHistoryArgs,
    ) -> Result<Then, HandlerError> {
        let limit = args.limit.unwrap_or(DEFAULT_ROLES_HISTORY);
        if limit < 1 {
            return Err(usage("{limit} must be at least 1").into());
        }
        let history = self.store.delegation_preferences_history(limit).await?;
        let revisions: Vec<WireRevision> = history.into_iter().map(wire_revision).collect();
        let text = args.render.then(|| history_text(&revisions));
        Then::answer(&DelegateRolesHistoryResult { revisions, text })
    }

    async fn run_delegate_roles_install(
        self: Arc<Self>,
        _: CancelCtx,
        _: Caller,
        args: DelegateRolesInstallArgs,
    ) -> Result<Then, HandlerError> {
        let live = self.store.delegation_preferences().await?;
        let mut next = live.clone();
        next.enabled = true;
        next.workflow_skill_enabled = true;
        for mut template in delegation_role_templates() {
            if next
                .roles
                .iter()
                .any(|role| role.builtin == template.builtin)
            {
                continue;
            }
            let stem = template.id.clone();
            let mut suffix = 2;
            while next.roles.iter().any(|role| role.id == template.id) {
                template.id = format!("{stem}-{suffix}");
                suffix += 1;
            }
            next.roles.push(template);
        }
        let note = cli_note(&args.message);
        let (installed, saved) = self
            .commit_delegation_preferences(&live, next, note, true)
            .await;
        let saved = saved.map_err(conflict_refusal)?;
        let table = args.render.then(|| table_text(&saved.config));
        let mut result = change_result(saved, installed, args.render);
        if let (Some(text), Some(table)) = (&mut result.text, table) {
            text.push_str(&table);
        }
        Then::answer(&result)
    }

    async fn run_delegate_roles_apply(
        self: Arc<Self>,
        _: CancelCtx,
        _: Caller,
        args: DelegateRolesApplyArgs,
    ) -> Result<Then, HandlerError> {
        let table = read_table(args.table.as_deref().map_or("", |table| table.get()));
        let table = table.map_err(|why| {
            let why = format!("read the table: {why}; the table takes the fields {{attn delegate roles show --json}} prints");
            refuse("not_a_table", why)
        })?;
        let revision = table.revision;
        let live = self.store.delegation_preferences().await?;
        let note = cli_note(&args.message);
        let (_, saved) = self
            .commit_delegation_preferences(&live, table, note, false)
            .await;
        let saved = saved.map_err(|err| match is_conflict(&err) {
            true => {
                let why = format!("the table changed after revision {revision}; export it again with {{attn delegate roles show --json}}");
                refuse("conflict", why).into()
            }
            false => HandlerError::from(err),
        })?;
        Then::answer(&change_result(saved, Vec::new(), args.render))
    }

    async fn run_delegate_roles_rollback(
        self: Arc<Self>,
        _: CancelCtx,
        _: Caller,
        args: DelegateRolesRollbackArgs,
    ) -> Result<Then, HandlerError> {
        let note = cli_note(&args.message);
        let restored = self
            .store
            .rollback_delegation_preferences(args.revision, note, delegation_preferences_changed())
            .await?;
        self.ensure_enabled_workflow_skills().await;
        self.announce_committed().await;
        Then::answer(&change_result(restored, Vec::new(), args.render))
    }

    async fn run_delegate_roles_add(
        self: Arc<Self>,
        _: CancelCtx,
        _: Caller,
        args: DelegateRolesAddArgs,
    ) -> Result<Then, HandlerError> {
        let (role, alternative) = role_target(&args.target)?;
        let model = RoleSelection::new(args.agent, args.chat, args.model, args.effort);
        let edit = |table: &mut DelegationPreferences| match alternative {
            Some(choice) => add_alternative(table, role, choice, args.name, args.when, &model),
            None => {
                let guidance = RoleGuidance {
                    name: args.name,
                    icon: args.icon,
                    description: args.description,
                    instructions: args.instructions,
                };
                add_role(table, role, args.builtin, guidance, &model);
                Ok(())
            }
        };
        self.edit_delegation_roles(&args.message, args.render, edit)
            .await
    }

    async fn run_delegate_roles_set(
        self: Arc<Self>,
        _: CancelCtx,
        _: Caller,
        args: DelegateRolesSetArgs,
    ) -> Result<Then, HandlerError> {
        let model = RoleSelection::new(args.agent, args.chat, args.model, args.effort);
        if args.fallback {
            if !args.target.is_empty() {
                let why = "{fallback} changes the fallback; leave out the role";
                return Err(refuse("fallback_with_target", why).into());
            }
            let edit = |table: &mut DelegationPreferences| {
                set_trimmed(&mut table.fallback.instructions, args.instructions);
                model.apply(&mut table.fallback.selection);
                Ok(())
            };
            return self
                .edit_delegation_roles(&args.message, args.render, edit)
                .await;
        }
        if args.target.is_empty() {
            return Err(usage("needs a role, or {fallback}").into());
        }
        let (role, alternative) = role_target(&args.target)?;
        let edit = |table: &mut DelegationPreferences| {
            let role = find_role(table, role)?;
            let Some(id) = alternative else {
                let guidance = RoleGuidance {
                    name: args.name,
                    icon: args.icon,
                    description: args.description,
                    instructions: args.instructions,
                };
                guidance.apply(role);
                let default = role.default_choice_id.clone();
                model.apply(&mut find_choice(role, &default)?.selection);
                return Ok(());
            };
            let choice = find_choice(role, id)?;
            set_trimmed(&mut choice.name, args.name);
            set_trimmed(&mut choice.when, args.when);
            model.apply(&mut choice.selection);
            if args.default {
                role.default_choice_id = id.into();
            }
            Ok(())
        };
        self.edit_delegation_roles(&args.message, args.render, edit)
            .await
    }

    async fn run_delegate_roles_copy(
        self: Arc<Self>,
        _: CancelCtx,
        _: Caller,
        args: DelegateRolesCopyArgs,
    ) -> Result<Then, HandlerError> {
        let edit = |table: &mut DelegationPreferences| {
            let source = find_role(table, &args.role)?.clone();
            let mut copied = expand_delegation_roles(&[source]).remove(0);
            copied.id = args.new_role;
            copied.builtin = None;
            copied.name += " (custom)";
            set_trimmed(&mut copied.name, args.name);
            let at = table.roles.iter().position(|role| role.id == args.role);
            table.roles.insert(at.map_or(0, |at| at + 1), copied);
            Ok(())
        };
        self.edit_delegation_roles(&args.message, args.render, edit)
            .await
    }

    async fn run_delegate_roles_rm(
        self: Arc<Self>,
        _: CancelCtx,
        _: Caller,
        args: DelegateRolesRmArgs,
    ) -> Result<Then, HandlerError> {
        let (role_id, alternative) = role_target(&args.target)?;
        let edit = |table: &mut DelegationPreferences| {
            let role = find_role(table, role_id)?;
            match alternative {
                Some(id) => {
                    find_choice(role, id)?;
                    role.choices.retain(|choice| choice.id != id);
                }
                None => table.roles.retain(|role| role.id != role_id),
            }
            Ok(())
        };
        self.edit_delegation_roles(&args.message, args.render, edit)
            .await
    }

    async fn run_delegate_roles_enable(
        self: Arc<Self>,
        _: CancelCtx,
        _: Caller,
        args: DelegateRolesEnableArgs,
    ) -> Result<Then, HandlerError> {
        let edit = |table: &mut DelegationPreferences| set_enabled(table, &args.role, true);
        self.edit_delegation_roles(&args.message, args.render, edit)
            .await
    }

    async fn run_delegate_roles_disable(
        self: Arc<Self>,
        _: CancelCtx,
        _: Caller,
        args: DelegateRolesDisableArgs,
    ) -> Result<Then, HandlerError> {
        let edit = |table: &mut DelegationPreferences| set_enabled(table, &args.role, false);
        self.edit_delegation_roles(&args.message, args.render, edit)
            .await
    }

    /// Installs the attn-workflow skill and keeps that the user wants it.
    pub async fn install_workflow_skill(
        self: &Arc<Self>,
        message: &str,
        render: bool,
    ) -> Result<Then, HandlerError> {
        let live = self.store.delegation_preferences().await?;
        let mut next = live.clone();
        next.workflow_skill_enabled = true;
        let note = cli_note(message);
        let (installed, saved) = self
            .commit_delegation_preferences(&live, next, note, true)
            .await;
        let saved = saved.map_err(conflict_refusal)?;
        Then::answer(&change_result(saved, installed, render))
    }

    async fn edit_delegation_roles(
        self: &Arc<Self>,
        message: &str,
        render: bool,
        edit: impl FnOnce(&mut DelegationPreferences) -> Edited + Send,
    ) -> Result<Then, HandlerError> {
        let live = self.store.delegation_preferences().await?;
        let mut next = live.clone();
        edit(&mut next)?;
        let note = cli_note(message);
        let (_, saved) = self
            .commit_delegation_preferences(&live, next, note, false)
            .await;
        let saved = saved.map_err(conflict_refusal)?;
        Then::answer(&change_result(saved, Vec::new(), render))
    }
}

fn is_conflict(err: &StoreError) -> bool {
    err.is(Kind::DelegationPreferencesConflict)
}

fn conflict_refusal(err: StoreError) -> HandlerError {
    if is_conflict(&err) {
        let why = "the table changed while this command ran; run it again";
        return refuse("conflict", why).into();
    }
    err.into()
}

fn change_result(
    revision: DelegationPreferencesRevision,
    installed: Vec<String>,
    render: bool,
) -> DelegateRolesChangeResult {
    let wire = wire_revision(revision);
    let text = render.then(|| change_text(&wire, &installed));
    DelegateRolesChangeResult {
        preferences: wire.preferences,
        restores: wire.restores,
        origin: wire.origin,
        message: wire.message,
        created_at: wire.created_at,
        changes: wire.changes,
        installed: Some(installed).filter(|paths| !paths.is_empty()),
        text,
    }
}

gojson::from_json! {
    /// The table as a person writes it. A field that it does not have is refused, where the wire's own types skip it.
    #[serde(deny_unknown_fields)]
    struct Table {
        enabled: bool,
        workflow_skill_enabled: bool,
        revision: i64,
        roles: Vec<TableRole>,
        fallback: TableFallback,
    }

    #[serde(deny_unknown_fields)]
    struct TableRole {
        id: String,
        builtin: Option<String>,
        name: String,
        icon: String,
        description: String,
        instructions: String,
        enabled: bool,
        default_choice_id: String,
        choices: Vec<TableChoice>,
    }

    #[serde(deny_unknown_fields)]
    struct TableChoice {
        id: String,
        name: String,
        when: String,
        off: Option<bool>,
        selection: TableSelection,
    }

    #[serde(deny_unknown_fields)]
    struct TableFallback {
        instructions: String,
        selection: TableSelection,
    }

    #[serde(deny_unknown_fields)]
    struct TableSelection {
        harness: String,
        kind: Option<String>,
        model: String,
        effort: String,
    }
}

impl From<Table> for DelegationPreferences {
    fn from(table: Table) -> Self {
        let roles = table.roles.into_iter();
        DelegationPreferences {
            enabled: table.enabled,
            workflow_skill_enabled: table.workflow_skill_enabled,
            revision: table.revision,
            roles: roles.map(DelegationRole::from).collect(),
            fallback: DelegationFallback {
                instructions: table.fallback.instructions,
                selection: table.fallback.selection.into(),
            },
        }
    }
}

impl From<TableRole> for DelegationRole {
    fn from(role: TableRole) -> Self {
        let choices = role.choices.into_iter();
        DelegationRole {
            id: role.id,
            builtin: role.builtin.map(BuiltinDelegationRole::from_wire),
            name: role.name,
            icon: role.icon,
            description: role.description,
            instructions: role.instructions,
            enabled: role.enabled,
            default_choice_id: role.default_choice_id,
            choices: choices.map(DelegationChoice::from).collect(),
        }
    }
}

impl From<TableChoice> for DelegationChoice {
    fn from(choice: TableChoice) -> Self {
        DelegationChoice {
            id: choice.id,
            name: choice.name,
            when: choice.when,
            off: choice.off,
            selection: choice.selection.into(),
        }
    }
}

impl From<TableSelection> for DelegationSelection {
    fn from(selection: TableSelection) -> Self {
        DelegationSelection {
            harness: selection.harness,
            kind: selection.kind.map(SessionKind::from_wire),
            model: selection.model,
            effort: selection.effort,
        }
    }
}

fn read_table(written: &str) -> Result<DelegationPreferences, String> {
    if written.is_empty() {
        return Err("EOF".into());
    }
    let mut table: Value = serde_json::from_str(written).map_err(|err| as_go_says(&err))?;
    fold_providers_into_models(&mut table);
    let table: Table = serde_json::from_value(table).map_err(|err| as_go_says(&err))?;
    Ok(table.into())
}

/// A table that was exported before providers became a part of the model names still has them beside.
fn fold_providers_into_models(table: &mut Value) {
    let roles = table.get_mut("roles").and_then(Value::as_array_mut);
    for role in roles.into_iter().flatten() {
        let choices = role.get_mut("choices").and_then(Value::as_array_mut);
        for choice in choices.into_iter().flatten() {
            fold_provider_into_model(choice.get_mut("selection"));
        }
    }
    let fallback = table.get_mut("fallback");
    fold_provider_into_model(fallback.and_then(|fallback| fallback.get_mut("selection")));
}

fn fold_provider_into_model(selection: Option<&mut Value>) {
    let Some(fields) = selection.and_then(Value::as_object_mut) else {
        return;
    };
    let Some(provider) = text_of(fields, "provider") else {
        return;
    };
    fields.remove("provider");
    let model = text_of(fields, "model").unwrap_or_default();
    if !provider.is_empty() && !model.is_empty() && !model.starts_with(&format!("{provider}/")) {
        fields.insert("model".into(), format!("{provider}/{model}").into());
    }
}

fn text_of(fields: &Map<String, Value>, name: &str) -> Option<String> {
    fields.get(name)?.as_str().map(str::to_string)
}

struct RoleSelection {
    agent: Option<String>,
    kind: Option<SessionKind>,
    model: Option<String>,
    effort: Option<String>,
}

/// A model or effort that is written as "default" is left to the harness.
pub fn harness_default(value: String) -> String {
    match &value[..] {
        "default" => String::new(),
        _ => value,
    }
}

impl RoleSelection {
    fn new(
        agent: Option<String>,
        chat: bool,
        model: Option<String>,
        effort: Option<String>,
    ) -> RoleSelection {
        RoleSelection {
            kind: asked_kind(chat, agent.is_some()),
            agent,
            model: model.map(harness_default),
            effort: effort.map(harness_default),
        }
    }

    fn apply(&self, selection: &mut DelegationSelection) {
        delegationprefs::apply_overrides(
            selection,
            self.agent.as_deref(),
            self.kind.as_ref(),
            self.model.as_deref(),
            self.effort.as_deref(),
        );
    }
}

/// The kind of session that a call asks for. One that names a harness and no chat asks for a terminal.
pub fn asked_kind(chat: bool, names_harness: bool) -> Option<SessionKind> {
    match (chat, names_harness) {
        (true, _) => Some(SessionKind::Chat),
        (false, true) => Some(SessionKind::Terminal),
        (false, false) => None,
    }
}

struct RoleGuidance {
    name: Option<String>,
    icon: Option<String>,
    description: Option<String>,
    instructions: Option<String>,
}

impl RoleGuidance {
    fn apply(self, role: &mut DelegationRole) {
        set_trimmed(&mut role.name, self.name);
        set_trimmed(&mut role.icon, self.icon);
        set_trimmed(&mut role.description, self.description);
        set_trimmed(&mut role.instructions, self.instructions);
    }
}

fn set_trimmed(field: &mut String, given: Option<String>) {
    if let Some(given) = given {
        *field = given.trim().into();
    }
}

/// The role that a text such as `build` or `build/fast` names, and the alternative.
fn role_target(target: &str) -> Result<(&str, Option<&str>), HandlerError> {
    let (role, alternative) = match target.split_once('/') {
        Some((role, alternative)) => (role, Some(alternative)),
        None => (target, None),
    };
    if role.is_empty() || alternative == Some("") {
        let target = quote(target);
        return Err(usage(format!("{target} is not a role or role/alternative")).into());
    }
    Ok((role, alternative))
}

fn add_role(
    table: &mut DelegationPreferences,
    id: &str,
    builtin: String,
    guidance: RoleGuidance,
    model: &RoleSelection,
) {
    let mut default = DelegationChoice {
        id: "default".into(),
        name: "Default".into(),
        ..DelegationChoice::default()
    };
    model.apply(&mut default.selection);
    let mut role = DelegationRole {
        id: id.into(),
        builtin: (!builtin.is_empty()).then(|| BuiltinDelegationRole::from_wire(builtin)),
        enabled: true,
        default_choice_id: default.id.clone(),
        choices: vec![default],
        ..DelegationRole::default()
    };
    guidance.apply(&mut role);
    table.roles.push(role);
}

fn add_alternative(
    table: &mut DelegationPreferences,
    role: &str,
    id: &str,
    name: Option<String>,
    when: Option<String>,
    model: &RoleSelection,
) -> Edited {
    let role = find_role(table, role)?;
    let mut choice = DelegationChoice {
        id: id.into(),
        name: id.into(),
        selection: default_selection(role),
        ..DelegationChoice::default()
    };
    set_trimmed(&mut choice.name, name);
    set_trimmed(&mut choice.when, when);
    model.apply(&mut choice.selection);
    role.choices.push(choice);
    Ok(())
}

/// Without a target, the whole table.
fn set_enabled(table: &mut DelegationPreferences, target: &str, enabled: bool) -> Edited {
    if target.is_empty() {
        table.enabled = enabled;
        return Ok(());
    }
    let (role, alternative) = role_target(target)?;
    let role = find_role(table, role)?;
    match alternative {
        Some(id) => find_choice(role, id)?.off = (!enabled).then_some(true),
        None => role.enabled = enabled,
    }
    Ok(())
}

fn find_role<'a>(
    table: &'a mut DelegationPreferences,
    id: &str,
) -> Result<&'a mut DelegationRole, HandlerError> {
    let found = table.roles.iter_mut().find(|role| role.id == id);
    found.ok_or_else(|| {
        let id = quote(id);
        refuse(
            "no_role",
            format!("no role {id}; {{attn delegate roles show}} lists them"),
        )
        .into()
    })
}

fn find_choice<'a>(
    role: &'a mut DelegationRole,
    id: &str,
) -> Result<&'a mut DelegationChoice, HandlerError> {
    let found = role.choices.iter_mut().find(|choice| choice.id == id);
    found.ok_or_else(|| {
        let why = format!("role {} has no alternative {}", quote(&role.id), quote(id));
        refuse("no_alternative", why).into()
    })
}

fn default_selection(role: &DelegationRole) -> DelegationSelection {
    let mut choices = role.choices.iter();
    let default = choices.find(|choice| choice.id == role.default_choice_id);
    default
        .map(|choice| choice.selection.clone())
        .unwrap_or_default()
}

fn alternatives(role: &DelegationRole) -> impl Iterator<Item = &DelegationChoice> {
    let choices = role.choices.iter();
    choices.filter(|choice| choice.id != role.default_choice_id)
}

fn change_text(wire: &WireRevision, installed: &[String]) -> String {
    let installed: String = installed
        .iter()
        .map(|path| format!("installed {path}\n"))
        .collect();
    let restores = wire.restores.map(|of| format!(" restores revision {of}"));
    format!(
        "{installed}revision {}{}\n{}undo: attn delegate roles rollback\n",
        wire.preferences.revision,
        restores.unwrap_or_default(),
        changes_text(&wire.changes)
    )
}

fn changes_text(changes: &[String]) -> String {
    if changes.is_empty() {
        return "  no changes\n".into();
    }
    changes
        .iter()
        .map(|change| format!("  {change}\n"))
        .collect()
}

fn table_text(table: &DelegationPreferences) -> String {
    let with_table_on = DelegationPreferences {
        enabled: true,
        ..expand_delegation_preferences(table)
    };
    let ready = delegationprefs::active(&with_table_on).roles;
    let (state, offered) = match table.enabled {
        true => ("on", ready.len()),
        false => ("off: agents choose harness and model themselves", 0),
    };
    let mut rows = Vec::new();
    for role in with_table_on.roles {
        let mut tags = Vec::new();
        if role.builtin.is_some() {
            tags.push("maintained");
        }
        if !role.enabled {
            tags.push("off");
        } else if !ready.iter().any(|offered| offered.id == role.id) {
            tags.push("needs a model");
        }
        rows.push([
            role.id.clone(),
            role.name.clone(),
            describe_selection(&default_selection(&role)),
            tags.join(", "),
        ]);
        rows.extend(alternatives(&role).map(|choice| {
            let when = choice.when.trim().split('\n').next().unwrap_or_default();
            [
                format!("  /{}", choice.id),
                choice.name.clone(),
                describe_selection(&choice.selection),
                match choice.off {
                    Some(true) => format!("off, when: {when}"),
                    _ => format!("when: {when}"),
                },
            ]
        }));
    }
    rows.push([
        "--fallback".into(),
        "Anything else".into(),
        describe_selection(&table.fallback.selection),
        String::new(),
    ]);
    format!(
        "delegation roles {state} · revision {} · {offered} of {} roles offered to agents\n\n{}",
        table.revision,
        table.roles.len(),
        in_columns(&rows)
    )
}

/// The rows with two spaces between the columns, as Go's tabwriter sets them.
fn in_columns<const N: usize>(rows: &[[String; N]]) -> String {
    let width = |column: usize| {
        let cells = rows.iter().map(|row| row[column].chars().count());
        cells.max().unwrap_or_default() + 2
    };
    let widths: [usize; N] = std::array::from_fn(width);
    let mut text = String::new();
    for row in rows {
        for (cell, width) in row[..N - 1].iter().zip(widths) {
            text += &format!("{cell:width$}");
        }
        text += &row[N - 1];
        text.push('\n');
    }
    text
}

fn role_text(role: &DelegationRole) -> String {
    let title = format!("{} {} ({})", role.icon, role.name, role.id);
    let mut text = title.trim().to_string();
    if role.builtin.is_some() {
        text += " · maintained by Attn; copy it to edit its guidance";
    }
    if !role.enabled {
        text += " · off";
    }
    text.push('\n');
    let sections = [
        ("description", role.description.trim()),
        ("instructions", role.instructions.trim()),
    ];
    for (name, words) in sections.iter().filter(|(_, words)| !words.is_empty()) {
        text += &format!("\n{name}:\n{words}\n");
    }
    let default = describe_selection(&default_selection(role));
    text += &format!("\ndefault ({}): {default}\n", role.default_choice_id);
    for choice in alternatives(role) {
        let off = match choice.off {
            Some(true) => " · off",
            _ => "",
        };
        text += &format!(
            "\nalternative {}/{} {}: {}{off}\nwhen: {}\n",
            role.id,
            choice.id,
            quote(&choice.name),
            describe_selection(&choice.selection),
            choice.when.trim()
        );
    }
    text
}

fn history_text(revisions: &[WireRevision]) -> String {
    if revisions.is_empty() {
        return "no revisions yet; the table has never been saved\n".into();
    }
    let entries = revisions.iter().enumerate().map(|(at, revision)| {
        let live = if at == 0 { " (live)" } else { "" };
        let mut parts = vec![format!("revision {}{live}", revision.preferences.revision)];
        parts.extend(revision.created_at.clone());
        parts.extend(revision.restores.map(|of| format!("restores {of}")));
        match revision.origin.as_ref() {
            Some(DelegationPreferencesOrigin::Settings) => parts.push("in Settings".into()),
            Some(DelegationPreferencesOrigin::Cli) => parts.push("from the CLI".into()),
            _ => {}
        }
        let message = revision.message.as_ref();
        let message = message.map(|message| format!("  {}\n", quote(message)));
        format!(
            "{}\n{}{}",
            parts.join(" · "),
            message.unwrap_or_default(),
            changes_text(&revision.changes)
        )
    });
    entries.collect::<Vec<_>>().join("\n")
}
