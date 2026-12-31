#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]

use std::fs;
use std::process::Command;
use std::thread;

use attn_protocol::{DesktopDockTileMessage, ProfileActionResultMessage};
use attn_test_programs::write_program;
use attn_testworld::{CLAUDE, World};

use super::mcp::{mcp_endpoint, mcp_script_response};

const PIPED_MANIFEST: &str = r#"name  = "files"
title = "Files"

[screen.list]
surface = "shown"
place   = "tile"

[data.shown]

[program.fs]
run  = ["./fs"]
when = "always"

[event.selected]
value = { path = "string" }
"#;

fn piped_program(fifo: &str) -> String {
    let quoted = format!("'{}'", fifo.replace('\'', r"'\''"));
    format!(
        "#!/bin/sh\nexec 3<>{quoted}\nwhile IFS= read -r said <&3; do printf '%s\\n' \"$said\"; done &\nwhile IFS= read -r line; do :; done\nkill $!\n"
    )
}

#[test]
fn an_agent_on_an_outpost_waits_for_an_event_of_a_home_tile_until_its_limit_or_the_link_drops() {
    let mut home = World::new(&[]);
    let outpost = World::new(&[CLAUDE]);
    let app = home.app();
    let paired = home.pair_outpost(&app, "studio", &outpost);

    let folder = home.path("files");
    fs::create_dir_all(&folder).unwrap();
    let say = home.path("say.fifo");
    assert!(Command::new("mkfifo").arg(&say).status().unwrap().success());
    fs::write(folder.join("module.toml"), PIPED_MANIFEST).unwrap();
    write_program(
        folder.join("fs"),
        piped_program(say.to_str().unwrap()),
        0o755,
    );

    for args in [
        &["settings", "set", "modules_enabled", "true"][..],
        &["module", "install", folder.to_str().unwrap()][..],
        &["module", "start", "files"][..],
    ] {
        let ran = home.attn(args, "");
        assert!(ran.accepted, "attn {args:?}: {}", ran.stderr);
    }

    let shop = outpost.path("shop");
    let spawned = home.try_spawn(&app, CLAUDE, &shop, |spawn| {
        spawn.host = Some(paired.id.clone());
    });
    assert!(spawned.success, "spawn claude: {:?}", spawned.error);
    let desktop_id = spawned.desktop_id.expect("spawn desktop id");
    let (tool_addr, tool_auth) = mcp_endpoint(&outpost.next_launched());

    let dock = DesktopDockTileMessage {
        desktop_id,
        edge: attn_protocol::LayoutDockEdge::Right,
        request_id: "dock-tile-files".into(),
        tile_id: "tile-files".into(),
        tile_kind: "module".into(),
        tile_params: Some(r#"{"module":"files","screen":"list"}"#.into()),
        ..DesktopDockTileMessage::new()
    };
    let docked: ProfileActionResultMessage = app.request(
        &dock,
        "profile_action_result",
        |r: &ProfileActionResultMessage| r.request_id == "dock-tile-files",
    );
    assert!(docked.success, "docking the tile: {:?}", docked.error);

    let script = r#"return "heard " + tile_wait({tile: "tile-files", event: "selected"}).path"#;

    let run_case = |name: &str, want: &str, end: &dyn Fn(u64)| {
        let home_armings = home.clock_armings();
        let outpost_armings = outpost.clock_armings();
        let addr = tool_addr.clone();
        let auth = tool_auth.clone();
        let call = thread::spawn(move || mcp_script_response(&addr, &auth, "attn_record", script));
        home.await_timer_since("tile-wait", home_armings);
        end(outpost_armings);
        let reply = call.join().unwrap().to_string();
        assert!(
            reply.contains(want),
            "{name} ended the wait with {reply}, want {want}"
        );
        home.await_timer_disarmed("tile-wait");
    };

    run_case("the event", "heard /x/a.csv", &|_| {
        fs::write(
            &say,
            "{\"event\":\"selected\",\"value\":{\"path\":\"/x/a.csv\"}}\n",
        )
        .unwrap();
    });
    run_case("the script's limit", "call_limit", &|outpost_armings| {
        outpost.fire_when_armed("agent-script-call", outpost_armings);
    });
    run_case("the link to the home dropping", "home_lost", &|_| {
        paired.drop_link(&app);
    });
}
