use std::sync::Arc;

use attn_asks::automation::DefinitionSpec;
use attn_foundation::command::HandlerError;
use attn_garden::profiles::numbered_desktop_ref;
use attn_protocol::{
    Desktop, LaunchDesktopGetMessage, LaunchDesktopItem, LaunchDesktopResultMessage,
    LaunchDesktopSetMessage, LaunchDesktopSetting, ProfileErrorCode, ProfileID, SessionID,
};
use attn_rt::bus::Event;
use attn_rt::golang::quote;
use attn_rt::receive::{Denied, From, Holds, Recovery, Rules, within_profile};
use attn_store::{Kind, StoreError};

use crate::prelude::*;
use attnd_base::daemon::command_scope::profile_asked;
use attnd_base::daemon::facts::{AUTOMATION_CHANGED, CREW_UPDATED};
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;

pub fn register(f: &mut Features) {
    f.commands.app(
        Daemon::launch_desktop_get,
        Holds,
        within_profile(|d: &Daemon, profile, m: &LaunchDesktopGetMessage| {
            Box::pin(d.require_launch_desktop_in_profile(
                profile,
                m.kind.as_str(),
                &m.item_id,
                None,
            ))
        }),
        Recovery::Served,
        Rules {
            unlogged: true,
            refuses: Some(|d, client, m: &LaunchDesktopGetMessage, refusal| {
                let refused = Err(refusal.reason().into());
                d.send_to_client(client, &message(&m.cmd, &m.request_id, refused));
            }),
            ..Rules::default()
        },
    );
    f.commands.app(
        Daemon::launch_desktop_set,
        Holds,
        within_profile(|d: &Daemon, profile, m: &LaunchDesktopSetMessage| {
            Box::pin(async move {
                let session = m.source_session_id.as_ref().map_or("", SessionID::as_str);
                d.require_client_profile(profile, profile_asked(&m.profile_id))
                    .await?;
                d.require_session_in_profile(profile, session).await?;
                let setting = m.setting.as_ref();
                d.require_launch_desktop_in_profile(profile, m.kind.as_str(), &m.item_id, setting)
                    .await
            })
        }),
        Recovery::Served,
        Rules {
            refuses: Some(|d, client, m: &LaunchDesktopSetMessage, refusal| {
                let refused = Err(refusal.reason().into());
                d.send_to_client(client, &message(&m.cmd, &m.request_id, refused));
            }),
            ..Rules::default()
        },
    );
}

/// What is asked of the desktop where a member or an automation launches. Without an item it is about them all.
#[derive(Default)]
pub struct LaunchDesktopAsk<'a> {
    /// The profile that the caller is in, or empty for one that sees them all.
    pub scope: &'a str,
    /// Automation or crew.
    pub kind: &'a str,
    pub id: &'a str,
    pub setting: Option<&'a LaunchDesktopSetting>,
    pub reference: Option<&'a str>,
    pub name: Option<&'a str>,
}

#[derive(Default)]
pub struct LaunchDesktops {
    pub item: Option<LaunchDesktopItem>,
    items: Vec<LaunchDesktopItem>,
    desktops: Vec<Desktop>,
}

fn message(
    action: &str,
    request: &str,
    result: Result<LaunchDesktops, String>,
) -> LaunchDesktopResultMessage {
    fn some<T>(of: Vec<T>) -> Option<Vec<T>> {
        Some(of).filter(|of| !of.is_empty())
    }
    let answer = LaunchDesktopResultMessage {
        action: action.into(),
        request_id: request.into(),
        ..LaunchDesktopResultMessage::new()
    };
    match result {
        Ok(found) => LaunchDesktopResultMessage {
            success: true,
            item: found.item,
            items: some(found.items),
            desktops: some(found.desktops),
            ..answer
        },
        Err(err) => LaunchDesktopResultMessage {
            error: Some(err),
            ..answer
        },
    }
}

pub fn wire_launch_setting(item: &attn_store::LaunchDesktopItem) -> LaunchDesktopSetting {
    LaunchDesktopSetting {
        desktop_id: Some(item.desktop_id.clone()).filter(|id| !id.is_empty()),
        desktop_name: None,
        label: Some(item.label.clone()),
    }
}

pub(super) fn wire_launch_item(item: attn_store::LaunchDesktopItem) -> LaunchDesktopItem {
    LaunchDesktopItem {
        setting: wire_launch_setting(&item),
        kind: attn_protocol::LaunchDesktopKind::from_wire(item.kind),
        item_id: item.id,
        name: item.name,
        profile_id: ProfileID::new(item.profile_id),
        confirmed: item.confirmed,
    }
}

/// The desktop that the setting names, or None when it names none.
pub fn store_launch_setting(
    setting: Option<&LaunchDesktopSetting>,
) -> Option<attn_store::LaunchDesktopSetting> {
    let setting = setting?;
    let chosen = attn_store::LaunchDesktopSetting {
        desktop_id: setting.desktop_id.clone().unwrap_or_default(),
        desktop_name: setting.desktop_name.clone().unwrap_or_default(),
        own: false,
    };
    (!chosen.desktop_id.is_empty() || !chosen.desktop_name.is_empty()).then_some(chosen)
}

#[methods]
impl Daemon {
    async fn require_launch_desktop_in_profile(
        &self,
        selected: &str,
        kind: &str,
        id: &str,
        setting: Option<&LaunchDesktopSetting>,
    ) -> Result<(), Denied> {
        let desktop = setting.and_then(|setting| setting.desktop_id.as_deref());
        self.require_desktop_in_profile(selected, desktop.unwrap_or_default())
            .await?;
        let id = id.trim();
        if id.is_empty() {
            return Ok(());
        }
        let owner = match self
            .store
            .across_profiles("authorize launch desktop item against selected profile")
            .launch_desktop_item(kind, id)
            .await
        {
            Ok(item) => item.profile_id,
            Err(_) => return Ok(()),
        };
        if owner.is_empty() || owner == selected {
            return Ok(());
        }
        let (owner, selected) = (quote(&owner), quote(selected));
        Err(Denied {
            reason: format!("{kind} {id} belongs to profile {owner}, not profile {selected}"),
            refusal: None,
        })
    }

    async fn launch_desktop_get(self: Arc<Self>, from: From<Self>, m: LaunchDesktopGetMessage) {
        let asked = LaunchDesktopAsk {
            scope: &from.profile,
            kind: m.kind.as_str(),
            id: &m.item_id,
            ..LaunchDesktopAsk::default()
        };
        let found = self.launch_desktops(asked).await;
        let found = found.map_err(|err| err.to_string());
        self.send_to_client(&from.client, &message(&m.cmd, &m.request_id, found));
    }

    async fn launch_desktop_set(self: Arc<Self>, from: From<Self>, m: LaunchDesktopSetMessage) {
        let asked = LaunchDesktopAsk {
            scope: &from.profile,
            kind: m.kind.as_str(),
            id: &m.item_id,
            setting: m.setting.as_ref(),
            reference: m.desktop_ref.as_deref(),
            name: m.desktop_name.as_deref(),
        };
        let set = self.launch_desktops(asked).await;
        let set = set.map_err(|err| err.to_string());
        self.send_to_client(&from.client, &message(&m.cmd, &m.request_id, set));
    }

    /// Sets where the item launches when the caller names a desktop, and reads what there is to choose from.
    pub async fn launch_desktops(
        &self,
        asked: LaunchDesktopAsk<'_>,
    ) -> Result<LaunchDesktops, HandlerError> {
        let LaunchDesktopAsk {
            scope, kind, id, ..
        } = asked;
        let writes = asked.setting.is_some() || asked.reference.is_some();
        let _automations = match kind == "automation" && writes {
            true => Some(self.crew.automations.lock().await),
            false => None,
        };
        if _automations.is_some() && self.automation_opens_no_desktop(scope, id).await? {
            return Err(
                "an automation that messages a member or runs a command opens no desktop".into(),
            );
        }
        if id.is_empty() && !writes {
            return self.every_launch_desktop(scope).await;
        }
        let store = self.store.for_profile(scope);
        if !scope.is_empty()
            && let Err(err) = store.launch_desktop_item(kind, id).await
            && err.is(Kind::Profile(ProfileErrorCode::CrossProfile))
        {
            return Err(err.into());
        }
        let mut chosen = store_launch_setting(asked.setting);
        if let Some(reference) = asked.reference {
            let item = store.launch_desktop_item(kind, id).await?;
            let named =
                self.launch_desktop_from_ref(&item.profile_id, &item.name, reference, asked.name);
            chosen = Some(named.await?);
        }
        let set = chosen.is_some();
        if let Some(chosen) = chosen {
            let fact = match kind {
                "crew" => CREW_UPDATED,
                _ => AUTOMATION_CHANGED,
            };
            let facts = vec![Event::new(fact, id)];
            store.set_launch_desktop(kind, id, chosen, facts).await?;
        }
        let (item, desktops) = store.launch_desktop_choices(kind, id).await?;
        let profile = item.profile_id.clone();
        let items = self
            .store
            .for_profile(&profile)
            .launch_desktop_items()
            .await?;
        let desktops = desktops.into_iter();
        let found = LaunchDesktops {
            item: Some(wire_launch_item(item)),
            items: items.into_iter().map(wire_launch_item).collect(),
            desktops: desktops
                .map(|desktop| self.protocol_desktop(desktop))
                .collect::<Result<_, _>>()?,
        };
        if set {
            self.publish_arrangement_changed(&profile).await;
            self.announce_committed().await;
        }
        Ok(found)
    }

    async fn every_launch_desktop(&self, scope: &str) -> Result<LaunchDesktops, HandlerError> {
        let profiles = match scope {
            "" => self.store.list_profiles(false).await?,
            _ => vec![self.store.live_profile(scope).await?],
        };
        let mut found = LaunchDesktops::default();
        for profile in profiles {
            let profile_store = self.store.for_profile(profile.id.as_str());
            let items = profile_store.launch_desktop_items().await?;
            found.items.extend(items.into_iter().map(wire_launch_item));
            let (_, desktops) = profile_store.arrangement().await?;
            for desktop in desktops {
                found.desktops.push(self.protocol_desktop(desktop)?);
            }
        }
        Ok(found)
    }

    async fn automation_opens_no_desktop(&self, scope: &str, id: &str) -> Result<bool, StoreError> {
        let Ok(id) = id.trim().parse() else {
            return Ok(false);
        };
        let store = self.store.for_profile(scope);
        let Some(definition) = store.automation_definition(id).await? else {
            return Ok(false);
        };
        let spec = serde_json::from_str::<DefinitionSpec>(&definition.spec_json);
        Ok(spec.is_ok_and(|spec| !spec.starts_agent()))
    }

    /// The desktop that a person or an agent names for an item: "own", or a digit, a name or an id. A numbered place with no
    /// desktop gets one when something launches there.
    pub async fn launch_desktop_from_ref(
        &self,
        profile: &str,
        item_name: &str,
        reference: &str,
        name: Option<&str>,
    ) -> Result<attn_store::LaunchDesktopSetting, HandlerError> {
        type Setting = attn_store::LaunchDesktopSetting;
        if reference == "own" {
            return Ok(match name.filter(|name| !name.trim().is_empty()) {
                None => Setting {
                    own: true,
                    ..Setting::default()
                },
                Some(name) => Setting {
                    desktop_name: name.into(),
                    ..Setting::default()
                },
            });
        }
        let profile = self.live_launch_profile(profile).await?;
        let missing = match self.resolve_desktop_ref(&profile, reference).await {
            Ok(_) if name.is_some() => {
                let refusal = "a desktop name needs a launch desktop of own or an empty slot";
                return Err(refusal.into());
            }
            Ok(desktop) => {
                return Ok(Setting {
                    desktop_id: desktop.id,
                    ..Setting::default()
                });
            }
            Err(err) => err,
        };
        match numbered_desktop_ref(profile.id.as_str(), reference) {
            Some(numbered) if missing.is(Kind::Profile(ProfileErrorCode::NotFound)) => {
                Ok(Setting {
                    desktop_id: numbered,
                    desktop_name: name.unwrap_or(item_name).into(),
                    own: false,
                })
            }
            _ => Err(missing.into()),
        }
    }
}
