use attn_protocol::{InitialStateMessage, Profile};
use attn_testkit::{Daemon, Target, World};

use super::{click, named, open, rest};

const SERVING: &str = "serving 127.0.0.1:7979";

fn home(settings: &[(&str, &str)]) -> Daemon {
    Daemon::scripted().state(InitialStateMessage {
        selected_profile_id: Some("work".into()),
        profiles: Some(vec![Profile {
            id: "work".into(),
            name: "Work".into(),
            ..Profile::default()
        }]),
        settings: Some(
            settings
                .iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                .collect(),
        ),
        ..InitialStateMessage::new()
    })
}

#[test]
fn the_attention_supervisor_shows_whether_this_machine_serves_brouts_api_and_offers_no_key_field() {
    let daemon = home(&[
        ("brout.state", SERVING),
        ("brout.secrets", "set (keychain)"),
    ]);
    let mut world = World::start(daemon);
    open(&mut world);
    click(&mut world, "settings.nav.experimental");

    assert!(
        named(&world, "settings.brout.state")
            .unwrap()
            .ends_with(SERVING)
    );
    assert!(
        world
            .screen()
            .find(Target::key("settings.setting.brout.typesafe_key"))
            .is_none(),
        "the TypeSafe key's field is gone"
    );
    rest(&mut world);
}
