//! Where a launch puts its session, and the profile it starts in.

use std::sync::Arc;

use attn_foundation::command::{Refusal, refuse};
use attn_garden::layouttree::{DIRECTION_HORIZONTAL, DIRECTION_VERTICAL};
use attn_garden::profiles::{
    self, Code, Desktop, PANE_KIND_AGENT, PANE_KIND_CHAT, PANE_STATUS_READY, Placement, Profile,
};
use attn_harness::Error;
use attn_protocol::go_values::{REFUSAL_INVALID_INPUT, REFUSAL_WRONG_STATE};
use attn_protocol::{ChatSignInPlace, Session, SessionPlacement};
use attn_rt::golang::quote;
use attn_store::{Kind as StoreKind, SessionPlacementRequest, StoreError};

use super::session_lifetime::is_chat;
use crate::daemon::Daemon;
use crate::daemon::websocket::WsClient;

#[derive(Clone, Debug, Default)]
pub struct LaunchPlacement {
    pub desktop_id: String,
    pub anchor_pane_id: String,
    pub direction: String,
    pub focus: bool,
    /// What the session belongs to when it is placed for that and not for a user, such as "crew", and its id.
    pub kind: String,
    pub item_id: String,
    pub reopen: bool,
    pub adds_terminal: bool,
    pub ask_id: String,
    pub move_check: String,
    pub chat_sign_in: Option<ChatSignInPlace>,
    pub terminal: String,
}

/// The launch that the terminal's machine waits to hear about, once no lock is held any more.
#[derive(Clone, Debug)]
pub struct LaunchCompletion {
    pub terminal: String,
    pub profile: String,
    pub run: String,
}

/// Where a launch ended up.
#[derive(Clone, Debug, Default)]
pub struct Placed {
    pub session: String,
    pub shown: String,
    pub desktop_id: String,
    pub pane_id: String,
    pub completion: Option<LaunchCompletion>,
}

impl LaunchPlacement {
    pub fn vertical() -> LaunchPlacement {
        LaunchPlacement {
            direction: DIRECTION_VERTICAL.into(),
            ..LaunchPlacement::default()
        }
    }

    pub fn beside(placement: Placement) -> LaunchPlacement {
        LaunchPlacement {
            desktop_id: placement.desktop_id,
            anchor_pane_id: placement.pane_id,
            ..LaunchPlacement::vertical()
        }
    }

    pub fn focused_beside(placement: Placement) -> LaunchPlacement {
        LaunchPlacement {
            focus: true,
            ..LaunchPlacement::beside(placement)
        }
    }

    /// Whether something else than a pane holds the terminal.
    pub fn holds(&self) -> bool {
        !self.ask_id.is_empty() || !self.move_check.is_empty() || self.chat_sign_in.is_some()
    }

    pub fn target_desktop<'a>(&'a self, profile: &'a Profile) -> &'a str {
        match self.desktop_id.is_empty() {
            true => &profile.current_desktop_id,
            false => &self.desktop_id,
        }
    }

    pub fn requested(asked: &SessionPlacement) -> LaunchPlacement {
        let given =
            |field: &Option<String>| field.as_deref().unwrap_or_default().trim().to_string();
        LaunchPlacement {
            desktop_id: given(&asked.desktop_id),
            anchor_pane_id: given(&asked.anchor_pane_id),
            direction: match asked.direction.as_deref() {
                Some(DIRECTION_HORIZONTAL) => DIRECTION_HORIZONTAL.into(),
                _ => DIRECTION_VERTICAL.into(),
            },
            ask_id: given(&asked.ask_id),
            move_check: given(&asked.move_check),
            chat_sign_in: asked.chat_sign_in.as_ref().map(|asked| ChatSignInPlace {
                agent: asked.agent.trim().into(),
            }),
            ..LaunchPlacement::default()
        }
    }
}

pub fn pane_kind(session: &Session) -> &'static str {
    match is_chat(session) {
        true => PANE_KIND_CHAT,
        false => PANE_KIND_AGENT,
    }
}

fn placement_rule(rule: impl std::fmt::Display) -> Refusal {
    refuse(REFUSAL_INVALID_INPUT, format!("placement rule: {rule}"))
}

pub fn check_chat_sign_in_placement(
    placement: &LaunchPlacement,
    is_shell: bool,
) -> Result<(), Refusal> {
    let agent = placement.chat_sign_in.as_ref();
    let agent = agent.map(|signs| signs.agent.as_str()).unwrap_or_default();
    if agent.is_empty() {
        return Err(placement_rule(
            "chat_sign_in names the harness that signs in",
        ));
    }
    let placed = [
        &placement.ask_id,
        &placement.move_check,
        &placement.desktop_id,
        &placement.anchor_pane_id,
    ];
    if placed.iter().any(|named| !named.is_empty()) {
        return Err(placement_rule(format!(
            "the sign-in to {agent} holds the terminal in place of a pane, so name no ask_id, move_check, desktop_id or anchor_pane_id beside chat_sign_in"
        )));
    }
    if !is_shell {
        return Err(placement_rule(
            "a chat sign-in holds only a shell; place an agent on a desktop",
        ));
    }
    Ok(())
}

pub fn check_move_check_placement(
    placement: &LaunchPlacement,
    is_shell: bool,
    host: &str,
) -> Result<(), Refusal> {
    let placed = [
        &placement.ask_id,
        &placement.desktop_id,
        &placement.anchor_pane_id,
    ];
    if placed.iter().any(|named| !named.is_empty()) {
        return Err(placement_rule(format!(
            "the {} check of a home move holds the terminal in place of a pane, so name no ask_id, desktop_id or anchor_pane_id beside move_check",
            placement.move_check
        )));
    }
    if !is_shell {
        return Err(placement_rule(
            "a home move check holds only a shell; place an agent on a desktop",
        ));
    }
    if host.is_empty() {
        return Err(placement_rule(
            "a home move check holds a shell on the move's target; name that machine as the host",
        ));
    }
    Ok(())
}

impl Daemon {
    pub async fn check_ask_placement(
        &self,
        profile: &Profile,
        placement: &LaunchPlacement,
        is_shell: bool,
    ) -> Result<(), Error> {
        let ask = &*placement.ask_id;
        if !placement.desktop_id.is_empty() || !placement.anchor_pane_id.is_empty() {
            return Err(placement_rule(format!(
                "ask {ask} holds the terminal in place of a pane, so name no desktop_id or anchor_pane_id beside ask_id"
            ))
            .into());
        }
        if !is_shell {
            return Err(
                placement_rule("an ask holds only a shell; place an agent on a desktop").into(),
            );
        }
        let not_open = || -> Error {
            let refusal = format!(
                "placement rule: ask {ask} is not open in profile {}, so it cannot hold a terminal",
                quote(&profile.name)
            );
            refuse(REFUSAL_WRONG_STATE, refusal).into()
        };
        let stored = match self.store.get_open_ask(ask).await {
            Err(err) if err.is(StoreKind::AskNotOpen) => return Err(not_open()),
            stored => stored?,
        };
        match self.read_ask(stored).await?.shown_in(&profile.id) {
            true => Ok(()),
            false => Err(not_open()),
        }
    }

    pub async fn live_launch_profile(&self, profile: &str) -> Result<Profile, Error> {
        let profile = profile.trim();
        if profile.is_empty() {
            return Err("missing profile_id: every agent belongs to a profile".into());
        }
        Ok(self.store.live_profile(profile).await?)
    }

    /// Finds the desktop while the launch can still be refused. One that is gone by now is no refusal.
    pub async fn check_launch_placement(
        &self,
        profile: &Profile,
        placement: Option<&LaunchPlacement>,
    ) -> Result<(), Error> {
        let Some(placement) = placement else {
            return Ok(());
        };
        if !placement.kind.is_empty() || placement.reopen {
            return Ok(());
        }
        let desktop = &*placement.desktop_id;
        match self.store.launch_desktop(&profile.id, desktop).await {
            Err(err) if !desktop.is_empty() && profile_not_found(&err) => Ok(()),
            found => Ok(found.map(drop)?),
        }
    }

    /// Places the session and tells of it, and shows the client that asked its arrangement before anybody else's change.
    pub async fn place_announcing(
        self: &Arc<Self>,
        session: &Session,
        placement: Option<&LaunchPlacement>,
        requester: Option<&Arc<WsClient>>,
        announced: Option<&'static str>,
    ) -> Result<Placed, Error> {
        let placing = async {
            let (placed, arranged) = self.store_launch_placement(session, placement).await?;
            if let Some(fact) = announced {
                #[expect(
                    clippy::disallowed_methods,
                    reason = "the app is told of the session once it is placed"
                )]
                self.publish_fact(fact, &session.id).await;
            }
            if let Some(profile) = arranged {
                self.publish_arrangement_changed(&profile).await;
            }
            if let Some(client) = requester.filter(|_| !placed.pane_id.is_empty()) {
                self.send_arrangement(client, &session.id).await;
            }
            Ok(placed)
        };
        match requester {
            Some(client) => self.holding_arrangements(client, placing).await,
            None => placing.await,
        }
    }

    /// The second is the profile whose arrangement changed.
    async fn store_launch_placement(
        &self,
        session: &Session,
        placement: Option<&LaunchPlacement>,
    ) -> Result<(Placed, Option<String>), Error> {
        let Some(placement) = placement else {
            return Ok((Placed::default(), None));
        };
        let (id, terminal) = (&*session.id, &*placement.terminal);
        if is_chat(session) && placement.holds() {
            return Err(format!("session {id} is a chat, which has no terminal an ask, a move check or a chat sign-in could hold").into());
        }
        let store = &self.store;
        let held = if let Some(sign_in) = &placement.chat_sign_in {
            Some(
                store
                    .place_in_chat_sign_in(id, terminal, sign_in.clone())
                    .await,
            )
        } else if !placement.move_check.is_empty() {
            let check = &placement.move_check;
            Some(store.place_in_move_check(id, terminal, check).await)
        } else if !placement.ask_id.is_empty() {
            let ask = &placement.ask_id;
            let placed = store.place_in_ask(id, terminal, ask).await;
            Some(placed.map_err(|err| match err.is(StoreKind::AskNotOpen) {
                true => StoreError::new(format!(
                    "ask {ask} closed before it could hold the terminal of session {id}"
                )),
                false => err,
            }))
        } else {
            None
        };
        if let Some(held) = held {
            if let Err(err) = &held {
                self.logf(&err.to_string());
            }
            held?;
            return Ok((Placed::default(), None));
        }
        let kind = pane_kind(session);
        let placed = if !placement.kind.is_empty() || placement.reopen {
            let (belongs, item) = (&*placement.kind, &*placement.item_id);
            store
                .place_background_session(id, kind, terminal, belongs, item, placement.reopen)
                .await
        } else {
            store
                .place_launched_session(SessionPlacementRequest {
                    desktop_id: placement.desktop_id.clone(),
                    session_id: id.into(),
                    kind: kind.into(),
                    runtime_id: terminal.into(),
                    anchor_pane_id: placement.anchor_pane_id.clone(),
                    direction: placement.direction.clone(),
                    title: session.label.clone(),
                    status: PANE_STATUS_READY.into(),
                    focus: placement.focus,
                    adds_terminal: placement.adds_terminal,
                    ..SessionPlacementRequest::default()
                })
                .await
        };
        let (desktop, pane_id) = placed.map_err(|err| {
            let err = err.context(format!(
                "cannot place session {id} in profile {}: placing it on desktop {} beside pane {} failed",
                session.profile_id,
                quote(&placement.desktop_id),
                quote(&placement.anchor_pane_id),
            ));
            self.logf(&err.to_string());
            err
        })?;
        let placed = Placed {
            desktop_id: desktop.id,
            pane_id,
            ..Placed::default()
        };
        Ok((placed, Some(desktop.profile_id)))
    }
}

impl Daemon {
    /// The desktop of the profile that a digit, an id or a name means. One of another profile is refused by its name.
    pub async fn resolve_desktop_ref(
        &self,
        profile: &Profile,
        named: &str,
    ) -> Result<Desktop, StoreError> {
        let arrangement = self.store.profile_arrangement(&profile.id).await;
        let name = quote(&profile.name);
        let (_, desktops) = arrangement
            .map_err(|err| err.context(format!("read the desktops of profile {name}")))?;
        let unknown = match profiles::resolve_desktop_ref(profile, &desktops, named) {
            Ok(desktop) => return Ok(desktop.clone()),
            Err(unknown) => unknown,
        };
        let Ok(elsewhere) = self.store.get_desktop(named.trim()).await else {
            return Err(unknown.into());
        };
        if elsewhere.profile_id == profile.id {
            return Err(unknown.into());
        }
        let Ok(owner) = self.store.get_profile(&elsewhere.profile_id).await else {
            return Err(unknown.into());
        };
        let crossed = format!(
            "desktop {} belongs to profile {}, not profile {name}; {}",
            elsewhere.id,
            quote(&owner.name),
            profiles::desktop_directory(profile, &desktops)
        );
        Err(profiles::Error::new(Code::CrossProfile, crossed).into())
    }

    /// The id of the desktop, also of a numbered one that no session has opened yet.
    pub async fn resolve_desktop_target(
        &self,
        profile: &Profile,
        named: &str,
    ) -> Result<String, StoreError> {
        match self.resolve_desktop_ref(profile, named).await {
            Ok(desktop) => Ok(desktop.id),
            Err(err) if profile_not_found(&err) => {
                profiles::numbered_desktop_ref(&profile.id, named).ok_or(err)
            }
            Err(err) => Err(err),
        }
    }
}

pub fn profile_not_found(err: &StoreError) -> bool {
    matches!(err.kind(), StoreKind::Profile(code) if code == Code::NotFound)
}
