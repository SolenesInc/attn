use attn_client::Desktop;
use attn_protocol::{Session, SessionID};
use attn_ui::Tokens;
use attn_ui::blocks::{Block, Notice};

pub(super) fn notices(
    sessions: &[Session],
    desktops: &[Desktop],
    viewing: &str,
) -> Vec<(SessionID, String)> {
    sessions
        .iter()
        .filter_map(|s| {
            let peers = s
                .conversation_shared_with
                .as_ref()
                .filter(|p| !p.is_empty())?;
            let open_in: Vec<String> = peers
                .iter()
                .map(|peer| where_open(peer, sessions, desktops, viewing))
                .collect();
            Some((
                s.id.clone(),
                format!("This conversation is also open in {}.", open_in.join(", ")),
            ))
        })
        .collect()
}

fn where_open(
    peer: &SessionID,
    sessions: &[Session],
    desktops: &[Desktop],
    viewing: &str,
) -> String {
    let named = sessions
        .iter()
        .find(|s| &s.id == peer)
        .map(|s| s.label.as_str())
        .filter(|l| !l.is_empty())
        .map_or_else(|| "another terminal".to_owned(), |l| format!("“{l}”"));
    let home = desktops.iter().find(|d| {
        d.panes
            .iter()
            .any(|p| !p.is_chat() && p.session_id == peer.as_str())
    });
    match home {
        None => named,
        Some(d) if d.id == viewing => format!("{named} on this desktop"),
        Some(d) => format!(
            "{named} on {}",
            crate::sidebar::model::desktop_title(d, desktops)
        ),
    }
}

pub(super) fn notice(session: &SessionID, lead: &str, t: &Tokens) -> Block {
    Notice::warn(
        format!("session.{session}.shared-conversation"),
        format!(
            "{lead} Two agent processes on one conversation split its history. Close one of them."
        ),
    )
    .build(t)
}
