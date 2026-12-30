use std::sync::Arc;

use attn_foundation::command::{Caller, HandlerError, Refusal, refuse};
use attn_markdown::json::Value;
use attn_modules::modules::{
    AttnKind, LocatedValue, Type, TypeKind, codes, read_tagged, stamp_untyped,
};
use attn_protocol::CallerPath;
use attn_rt::CancelCtx;
use attn_rt::golang::filepath;

use crate::prelude::*;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

pub(crate) fn stamp_program_typed(declared: &Type, value: &mut Value, machine: &str) -> bool {
    if !declared.takes_located() || machine.is_empty() {
        return false;
    }
    match declared.kind {
        TypeKind::File | TypeKind::Folder => {
            let Some(kind) = declared.kind.attn_kind() else {
                return false;
            };
            match value {
                Value::String(raw) if filepath::is_abs(raw) => {
                    *value = LocatedValue::new(kind, raw, machine).to_value();
                    true
                }
                Value::Object(_) if read_tagged(value).is_some_and(|t| t.kind == kind) => {
                    stamp_untyped(value, machine)
                }
                _ => false,
            }
        }
        TypeKind::List => {
            let (Value::Array(items), Some(of)) = (value, &declared.of) else {
                return false;
            };
            let mut changed = false;
            for item in items.iter_mut() {
                changed |= stamp_program_typed(of, item, machine);
            }
            changed
        }
        TypeKind::Table => {
            let Value::Object(fields) = value else {
                return false;
            };
            let mut changed = false;
            for field in &declared.fields {
                if !field.field_type.takes_located() {
                    continue;
                }
                if let Some(item) = fields.get_mut(&field.name) {
                    changed |= stamp_program_typed(&field.field_type, item, machine);
                }
            }
            changed
        }
        _ => false,
    }
}

fn prefix_error(at: &str, err: HandlerError) -> HandlerError {
    let prefix = format!("{at}: ");
    let placeholder = format!("{{{at}}} ");
    if let Some(refusal) = err.downcast_ref::<Refusal>() {
        let trimmed = refusal
            .message
            .strip_prefix(&placeholder)
            .unwrap_or(&refusal.message);
        let message = if trimmed.starts_with(&prefix) {
            trimmed.to_owned()
        } else {
            format!("{prefix}{trimmed}")
        };
        return Refusal {
            code: refusal.code.clone(),
            message,
            fix: refusal.fix.clone(),
            arguments: refusal.arguments,
        }
        .into();
    }
    let text = err.to_string();
    let trimmed = text.strip_prefix(&placeholder).unwrap_or(&text);
    let message = if trimmed.starts_with(&prefix) {
        trimmed.to_owned()
    } else {
        format!("{prefix}{trimmed}")
    };
    refuse(codes::BAD_VALUE, message).into()
}

#[methods]
impl Daemon {
    pub(crate) async fn resolve_handed_value(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        caller: &Caller,
        profile: &str,
        declared: &Type,
        at: &str,
        value: Value,
    ) -> Result<Value, HandlerError> {
        if !declared.takes_located() {
            return Ok(value);
        }
        Box::pin(self.resolve_slot(ctx, caller, profile, declared, at, value)).await
    }

    async fn resolve_slot(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        caller: &Caller,
        profile: &str,
        declared: &Type,
        at: &str,
        mut value: Value,
    ) -> Result<Value, HandlerError> {
        match declared.kind {
            TypeKind::File => {
                self.resolve_located(ctx, caller, profile, AttnKind::File, at, value)
                    .await
            }
            TypeKind::Folder => {
                self.resolve_located(ctx, caller, profile, AttnKind::Folder, at, value)
                    .await
            }
            TypeKind::List => {
                let Some(of) = &declared.of else {
                    return Ok(value);
                };
                let Value::Array(ref mut items) = value else {
                    return Ok(value);
                };
                for (i, item) in items.iter_mut().enumerate() {
                    let held = std::mem::replace(item, Value::Null);
                    *item = Box::pin(self.resolve_slot(
                        ctx,
                        caller,
                        profile,
                        of,
                        &format!("{at}[{i}]"),
                        held,
                    ))
                    .await?;
                }
                Ok(value)
            }
            TypeKind::Table => {
                let Value::Object(ref mut fields) = value else {
                    return Ok(value);
                };
                for field in &declared.fields {
                    if !field.field_type.takes_located() {
                        continue;
                    }
                    let Some(given) = fields.remove(&field.name) else {
                        continue;
                    };
                    let resolved = Box::pin(self.resolve_slot(
                        ctx,
                        caller,
                        profile,
                        &field.field_type,
                        &format!("{at}.{}", field.name),
                        given,
                    ))
                    .await?;
                    fields.insert(field.name.clone(), resolved);
                }
                Ok(value)
            }
            _ => Ok(value),
        }
    }

    async fn resolve_located(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        caller: &Caller,
        profile: &str,
        kind: AttnKind,
        at: &str,
        mut value: Value,
    ) -> Result<Value, HandlerError> {
        match value {
            Value::String(raw_path) => {
                let (host, path) = match self
                    .read_machine_path(&raw_path)
                    .await
                    .map_err(|err| prefix_error(at, err))?
                {
                    Some((machine, rest)) => {
                        let host = if machine.is_here() {
                            String::new()
                        } else {
                            machine.id().to_owned()
                        };
                        (host, rest)
                    }
                    None => {
                        let asked = CallerPath {
                            arg: at.into(),
                            value: raw_path.clone(),
                            ..CallerPath::default()
                        };
                        let (resolved, _) = self
                            .caller_path(ctx, caller, asked)
                            .await
                            .map_err(|err| prefix_error(at, err))?;
                        (self.origin_host(ctx), resolved)
                    }
                };
                let placed = match kind {
                    AttnKind::File => self.placed_file(ctx, profile, &host, &path).await,
                    AttnKind::Folder => self.placed_folder(ctx, profile, &host, &path).await,
                };
                let (machine_id, canonical) = placed.map_err(|err| prefix_error(at, err))?;
                Ok(LocatedValue::new(kind, &canonical, &machine_id).to_value())
            }
            Value::Object(_) => {
                if let Some(tagged) = read_tagged(&value)
                    && tagged.kind == kind
                    && filepath::is_abs(&tagged.path)
                {
                    if tagged.machine.is_empty() {
                        stamp_untyped(&mut value, &self.store.machine_id());
                    }
                    return Ok(value);
                }
                Ok(value)
            }
            other => Ok(other),
        }
    }
}
