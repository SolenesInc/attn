use attn_foundation::setting;
use attn_rt::golang::quote;
use attn_rt::golang::text::to_lower;

use crate::daemon::{Daemon, Features};

const PHONE_PUSH_ROLES: [&str; 6] = [
    "crew",
    "orchestrator",
    "builder",
    "pathfinder",
    "prototyper",
    "other",
];

/// Which agents a phone hears of, and whether every ask tells it.
pub struct PhonePushRules {
    /// None for every role.
    roles: Option<Vec<&'static str>>,
    pub asks_always: bool,
}

impl PhonePushRules {
    pub fn roles_value(&self) -> String {
        match &self.roles {
            None => "all".into(),
            Some(roles) if roles.is_empty() => "none".into(),
            Some(roles) => roles.join(","),
        }
    }
}

/// None for every role.
fn parse_phone_push_roles(value: &str) -> Result<Option<Vec<&'static str>>, String> {
    let value = to_lower(value);
    let named: Vec<&str> = match value.trim() {
        "" | "all" => return Ok(None),
        "none" => Vec::new(),
        named => named.split(',').collect(),
    };
    if let Some(unknown) = named
        .iter()
        .find(|role| !PHONE_PUSH_ROLES.contains(&role.trim()))
    {
        return Err(format!(
            "{} is all, none, or a comma list of {}; {} is not one of them",
            setting::PHONE_PUSH_ROLES,
            PHONE_PUSH_ROLES.join(", "),
            quote(unknown)
        ));
    }
    let known = PHONE_PUSH_ROLES.into_iter();
    let chosen = known.filter(|known| named.iter().any(|role| role.trim() == *known));
    Ok(Some(chosen.collect()))
}

fn parse_phone_push_asks_always(value: &str) -> Result<bool, String> {
    match to_lower(value).trim() {
        "" | "on" => Ok(true),
        "off" => Ok(false),
        _ => Err(format!(
            "{} is on or off, not {}",
            setting::PHONE_PUSH_ASKS_ALWAYS,
            quote(value)
        )),
    }
}

pub fn register(f: &mut Features) {
    f.setting_check(&setting::PHONE_PUSH_ROLES, |_, _, value| async move {
        parse_phone_push_roles(&value).map(|_| ())
    });
    f.setting_check(&setting::PHONE_PUSH_ASKS_ALWAYS, |_, _, value| async move {
        parse_phone_push_asks_always(&value).map(|_| ())
    });
}

impl Daemon {
    pub async fn phone_push_rules(&self, profile: &str) -> PhonePushRules {
        let stored = |of: &'static setting::Setting| self.store.profile_setting(profile, &of.key);
        let roles = parse_phone_push_roles(&stored(&setting::PHONE_PUSH_ROLES).await);
        let roles = roles.unwrap_or_else(|err| {
            self.logf(&format!("phone push: {err}; notifying every role"));
            None
        });
        let asks_always =
            parse_phone_push_asks_always(&stored(&setting::PHONE_PUSH_ASKS_ALWAYS).await);
        let asks_always = asks_always.unwrap_or_else(|err| {
            self.logf(&format!("phone push: {err}; asks always notify"));
            true
        });
        PhonePushRules { roles, asks_always }
    }
}
