use serde::{Deserialize, Serialize};

use super::opt::{Null, nullable_list, parse_object};
use super::opt::{Raw, parse, present};
use super::{Effects, Error, OutboundRequest, State};

#[derive(Debug, Clone, Default, Serialize)]
pub struct ApplyFlagSettingsRequest {
    pub settings: Option<Raw>,
}

impl OutboundRequest for ApplyFlagSettingsRequest {
    const SUBTYPE: &'static str = "apply_flag_settings";
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct ReloadOutputStylesRequest {}

impl OutboundRequest for ReloadOutputStylesRequest {
    const SUBTYPE: &'static str = "reload_output_styles";
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ReloadPluginsOptions {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hold_on_cache_impact: Option<bool>,
    #[serde(skip_serializing_if = "Null::is_absent")]
    pub add_plugins: Null<Vec<Raw>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub refuse_if_busy: Option<bool>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ReloadPluginsRequest {
    #[serde(
        rename(serialize = "hold_on_cache_impact", deserialize = "holdOnCacheImpact"),
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub hold_on_cache_impact: Option<bool>,
    #[serde(
        rename(serialize = "add_plugins", deserialize = "addPlugins"),
        deserialize_with = "nullable_list",
        skip_serializing_if = "Null::is_absent"
    )]
    pub add_plugins: Null<Vec<Raw>>,
    #[serde(
        rename(serialize = "refuse_if_busy", deserialize = "refuseIfBusy"),
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub refuse_if_busy: Option<bool>,
}

impl OutboundRequest for ReloadPluginsRequest {
    const SUBTYPE: &'static str = "reload_plugins";
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct ReloadSkillsRequest {}

impl OutboundRequest for ReloadSkillsRequest {
    const SUBTYPE: &'static str = "reload_skills";
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct UpdateSettingsRequest {
    pub source: String,
    pub settings: Option<Raw>,
}

impl OutboundRequest for UpdateSettingsRequest {
    const SUBTYPE: &'static str = "update_settings";
}

pub(super) fn call_apply_flag_settings(
    s: &mut State,
    reference: &str,
    args: &[Raw],
    to: &mut dyn Effects,
) -> Result<(), Error> {
    let Some(settings) = settings_argument(args, 0).cloned() else {
        return Err(Error::Other(
            "claudesdk: applyFlagSettings takes a settings object".into(),
        ));
    };
    let request = ApplyFlagSettingsRequest {
        settings: Some(settings),
    };
    s.call(reference.into(), request.into(), to);
    Ok(())
}

pub(super) fn call_reload_output_styles(
    s: &mut State,
    reference: &str,
    _args: &[Raw],
    to: &mut dyn Effects,
) -> Result<(), Error> {
    s.call(reference.into(), ReloadOutputStylesRequest {}.into(), to);
    Ok(())
}

pub(super) fn call_reload_plugins(
    s: &mut State,
    reference: &str,
    args: &[Raw],
    to: &mut dyn Effects,
) -> Result<(), Error> {
    let request = match settings_argument(args, 0) {
        Some(options) => parse_object::<ReloadPluginsRequest>(options.get())
            .map_err(|e| Error::Other(format!("claudesdk: reloadPlugins options: {e}")))?,
        None => ReloadPluginsRequest::default(),
    };
    s.call(reference.into(), request.into(), to);
    Ok(())
}

pub(super) fn call_reload_skills(
    s: &mut State,
    reference: &str,
    _args: &[Raw],
    to: &mut dyn Effects,
) -> Result<(), Error> {
    s.call(reference.into(), ReloadSkillsRequest {}.into(), to);
    Ok(())
}

pub(super) fn call_update_settings(
    s: &mut State,
    reference: &str,
    args: &[Raw],
    to: &mut dyn Effects,
) -> Result<(), Error> {
    let source = settings_argument(args, 0).and_then(|a| parse::<String>(a.get()).ok());
    let settings = settings_argument(args, 1).cloned();
    let (Some(source), Some(settings)) = (source, settings) else {
        return Err(Error::Other(
            "claudesdk: updateSettings takes a source and a settings object".into(),
        ));
    };
    let request = UpdateSettingsRequest {
        source,
        settings: Some(settings),
    };
    s.call(reference.into(), request.into(), to);
    Ok(())
}

fn settings_argument(args: &[Raw], i: usize) -> Option<&Raw> {
    args.get(i).filter(|a| a.get() != "null")
}
