use attn_garden::layouttree::DIRECTION_VERTICAL;
use attn_garden::profiles::Placement;
use attn_protocol::{ChatSignInPlace, ProfileErrorCode};
use attn_store::{Kind as StoreKind, StoreError};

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
    /// The session gets no tile. Its terminal is still its own.
    pub off_desktop: bool,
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

    pub fn nowhere() -> LaunchPlacement {
        LaunchPlacement {
            off_desktop: true,
            ..LaunchPlacement::vertical()
        }
    }
}

pub fn profile_not_found(err: &StoreError) -> bool {
    matches!(err.kind(), StoreKind::Profile(code) if *code == ProfileErrorCode::NotFound)
}
