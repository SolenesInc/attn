use attn_protocol::{
    ProfileID, SessionLedgerEntry, SessionReopenResult, SessionReopenResultMessage,
};
use attn_testkit::World;

use super::{close_event, closed, entry, has, hold, name, shown_session, world};

fn closed_by_supervisor(reason: &str) -> SessionLedgerEntry {
    let mut row = closed(entry("docs", "Docs pass", 0), "supervisor");
    row.close_reason = Some(reason.into());
    row
}

fn offer(world: &World) -> Option<String> {
    has(world, "notice.offer").then(|| name(world, "notice.offer"))
}

#[test]
fn a_close_the_supervisor_made_offers_reopen_which_brings_the_agent_back_to_a_desktop() {
    for reason in [
        "it had finished and its turn was settled",
        "its seed docs-pass was harvested",
    ] {
        let mut world = world();
        let asked = hold(&world, "session_reopen");
        close_event(&mut world, closed_by_supervisor(reason));
        assert_eq!(
            offer(&world).as_deref(),
            Some("attn closed Docs pass Resume"),
            "{reason}"
        );

        super::click(&mut world, "notice.offer");
        let asked = asked.lock().unwrap().clone();
        assert_eq!(asked.len(), 1, "{reason}");
        assert_eq!(
            (asked[0]["session_id"].as_str(), asked[0]["action"].as_str()),
            (Some("docs"), Some("reopen")),
            "{reason}"
        );
        world.daemon.reply_to(
            &asked[0],
            SessionReopenResultMessage {
                success: true,
                result: Some(SessionReopenResult {
                    session_id: attn_protocol::SessionID::new("docs"),
                    action: attn_protocol::SessionReopenAction::Reopen,
                    ..SessionReopenResult::default()
                }),
                ..SessionReopenResultMessage::new()
            },
        );
        world.settle();
        assert_eq!(shown_session(&world), ["docs"], "{reason}");
    }
}

#[test]
fn a_close_the_supervisor_made_in_another_profile_offers_nothing_here() {
    let mut world = world();
    let mut row = closed_by_supervisor("it had finished and its turn was settled");
    row.profile_id = ProfileID::new("home");
    close_event(&mut world, row);
    assert_eq!(offer(&world), None);
}
