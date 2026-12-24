use super::{Error, Options};

pub(super) fn argv_permission_prompts(o: &Options) -> Vec<String> {
    o.permission_prompts
        .iter()
        .map(|prompts| format!("--permission-prompts={prompts}"))
        .collect()
}

pub(super) fn argv_allow_dangerously_skip_permissions(o: &Options) -> Vec<String> {
    if o.allow_dangerously_skip_permissions.unwrap_or(false) {
        return vec!["--allow-dangerously-skip-permissions".to_string()];
    }
    Vec::new()
}

pub(super) fn refuse_permissions(o: &Options) -> Result<(), Error> {
    let named = o
        .permission_prompt_tool_name
        .as_ref()
        .is_some_and(|name| !name.is_empty());
    if o.can_use_tool.is_some() && named {
        return Err(Error::Option {
            option: "canUseTool".into(),
            reason: "cannot be combined with permissionPromptToolName".into(),
        });
    }
    Ok(())
}
