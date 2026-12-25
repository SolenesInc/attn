use attn_foundation::setting;
use attn_links::homegateway::*;
use attn_rt::bus::Event;
use attn_rt::golang::quote;
use attn_rt::golang::text::to_lower;
use attn_store::ProfileSettingChange;

use super::phone_push_fit::ASK;
use crate::daemon::facts::SETTING_CHANGED;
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

/// As a phone is told of them.
pub fn home_gateway_push_rules(rules: &PhonePushRules) -> HomeGatewayPushRules {
    let (notify, roles) = match &rules.roles {
        None => (HOME_GATEWAY_PUSH_NOTIFY_ALL, &[][..]),
        Some(roles) if roles.is_empty() => (HOME_GATEWAY_PUSH_NOTIFY_NONE, &[][..]),
        Some(roles) => (HOME_GATEWAY_PUSH_NOTIFY_ROLES, &roles[..]),
    };
    HomeGatewayPushRules {
        notify: notify.into(),
        roles: roles.iter().map(|role| (*role).into()).collect(),
        asks_always: rules.asks_always,
    }
}

pub fn parse_home_gateway_push_rules(
    wire: &HomeGatewayPushRules,
) -> Result<PhonePushRules, String> {
    let roles = match &wire.notify[..] {
        HOME_GATEWAY_PUSH_NOTIFY_ALL => None,
        HOME_GATEWAY_PUSH_NOTIFY_NONE => Some(Vec::new()),
        HOME_GATEWAY_PUSH_NOTIFY_ROLES => {
            let named: Vec<String> = wire
                .roles
                .iter()
                .map(|role| to_lower(role.trim()))
                .collect();
            let unknown = named
                .iter()
                .position(|role| !PHONE_PUSH_ROLES.contains(&&role[..]));
            if let Some(at) = unknown {
                return Err(format!(
                    "{} is a list of {}; {} is not one of them",
                    setting::PHONE_PUSH_ROLES,
                    PHONE_PUSH_ROLES.join(", "),
                    quote(&wire.roles[at])
                ));
            }
            let known = PHONE_PUSH_ROLES.into_iter();
            Some(
                known
                    .filter(|known| named.iter().any(|role| role == known))
                    .collect(),
            )
        }
        notify => {
            return Err(format!(
                "notify is all, none or roles, not {}",
                quote(notify)
            ));
        }
    };
    Ok(PhonePushRules {
        roles,
        asks_always: wire.asks_always,
    })
}

impl PhonePushRules {
    pub fn roles_value(&self) -> String {
        match &self.roles {
            None => "all".into(),
            Some(roles) if roles.is_empty() => "none".into(),
            Some(roles) => roles.join(","),
        }
    }

    fn allows(&self, role: &str, kind: &str) -> bool {
        let chosen = self.roles.as_ref();
        chosen.is_none_or(|roles| roles.contains(&role)) || kind == ASK && self.asks_always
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

    pub async fn phone_push_rules_allow(&self, profile: &str, session: &str, kind: &str) -> bool {
        let rules = self.phone_push_rules(profile).await;
        rules.roles.is_none() || rules.allows(self.phone_push_role_of(session).await, kind)
    }

    async fn phone_push_role_of(&self, session: &str) -> &'static str {
        const OTHER: &str = "other";
        if session.is_empty() {
            return OTHER;
        }
        if self.crew_member_for_session(session).await.is_some()
            || self.is_chief_of_staff_session(session).await
        {
            return "crew";
        }
        let role = self
            .store
            .session_delegation_role(&session.to_string())
            .await;
        let role = role.unwrap_or_else(|err| {
            self.logf(&format!("session delegation roles: {err}"));
            None
        });
        let builtin = role.and_then(|role| role.builtin).unwrap_or_default();
        let known = PHONE_PUSH_ROLES.into_iter().find(|role| *role == builtin);
        known.unwrap_or(OTHER)
    }

    pub async fn set_phone_push_rules(
        &self,
        profile: &str,
        rules: &PhonePushRules,
    ) -> Result<(), String> {
        let asks = match rules.asks_always {
            true => "on",
            false => "off",
        };
        let of = [
            (&setting::PHONE_PUSH_ROLES, rules.roles_value()),
            (&setting::PHONE_PUSH_ASKS_ALWAYS, asks.into()),
        ];
        let facts = of
            .iter()
            .map(|(setting, _)| Event::new(SETTING_CHANGED, &setting.key));
        let facts = facts.collect();
        let changes = of.into_iter().map(|(setting, value)| ProfileSettingChange {
            key: setting.key.to_string(),
            value,
        });
        let set = self
            .store
            .for_profile(profile)
            .set_settings(changes.collect(), facts)
            .await;
        set.map_err(|err| err.to_string())?;
        self.announce_committed().await;
        Ok(())
    }
}
