use std::fs;
use std::os::unix::fs::symlink;
use std::path::PathBuf;

use attn_protocol::{
    AddOutpostMessage, OutpostInfo, OutpostNotebookState, OutpostState, OutpostsUpdatedMessage,
    RepairOutpostMessage,
};
use attn_test_programs::write_program;

use crate::{App, World};

/// A paired outpost connected to a home world over a local fake `ssh` script.
pub struct PairedOutpost {
    pub id: String,
    pub name: String,
    road: Road,
}

/// How the fake `ssh` of a home reaches a machine.
pub struct Road {
    master: PathBuf,
    offline: PathBuf,
    bridge_pid: PathBuf,
}

fn is_in_sync(outpost: &OutpostInfo) -> bool {
    let notebook = outpost.notebook.as_ref();
    outpost.state == OutpostState::Connected
        && notebook.is_some_and(|notebook| notebook.state == OutpostNotebookState::InSync)
}

fn shell_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', r"'\''"))
}

impl World {
    /// Has `ssh` on the home's PATH reach `outpost` under the destination `name`.
    pub fn lay_road(&self, name: &str, outpost: &World) -> Road {
        let local_bin = outpost.home().join(".local/bin");
        fs::create_dir_all(&local_bin).unwrap();
        for (target, bin) in [
            (local_bin.join("attn"), World::attn_bin()),
            (local_bin.join("attnd"), World::attnd_bin()),
            (local_bin.join("attn-pty-host"), World::pty_host_bin()),
        ] {
            if !target.exists() {
                symlink(bin, &target).unwrap();
            }
        }
        let state_dir = self.data().join(format!("ssh-{name}"));
        fs::create_dir_all(&state_dir).unwrap();
        let master = state_dir.join("master");
        let offline = state_dir.join("offline");
        let bridge_pid = state_dir.join("bridge.pid");
        let linux_bin = state_dir.join("linux-bin");
        fs::create_dir_all(&linux_bin).unwrap();
        for (name, answer) in [("uname", "Linux x86_64"), ("busctl", "b false")] {
            write_program(
                linux_bin.join(name),
                format!("#!/bin/sh\necho {answer}\n"),
                0o755,
            );
        }
        let mut env_args = String::new();
        for (k, v) in outpost.env_vars() {
            let v = match k.as_str() {
                "PATH" => format!("{}:{v}", linux_bin.display()),
                _ => v.clone(),
            };
            env_args.push(' ');
            env_args.push_str(&shell_quote(&format!("{k}={v}")));
        }
        let script = format!(
            "#!/bin/sh\nfor last; do :; done\nMASTER={master}\nOFFLINE={offline}\nBRIDGE_PID={bridge_pid}\ncase \"$*\" in\n  *\"-O check\"*) [ -e \"$MASTER\" ] || {{ echo \"Control socket connect: No such file\" >&2; exit 255; }};;\n  *\"-O exit\"*) [ -e \"$MASTER\" ] || {{ echo \"Control socket connect: No such file\" >&2; exit 255; }}; rm -f \"$MASTER\";;\n  *\" -N \"*)\n    [ -e \"$OFFLINE\" ] && {{ echo \"ssh: connect to host {name} port 22: No route to host\" >&2; exit 255; }}\n    echo up > \"$MASTER\";;\n  *)\n    [ -e \"$OFFLINE\" ] && {{ echo \"ssh: connect to host {name} port 22: No route to host\" >&2; exit 255; }}\n    case \"$last\" in\n      *_bridge*) echo $$ > \"$BRIDGE_PID\"; exec env -i{env_args} /bin/sh -c \"exec $last\";;\n      *) exec env -i{env_args} /bin/sh -c \"$last\";;\n    esac;;\nesac\n",
            master = shell_quote(master.to_str().unwrap()),
            offline = shell_quote(offline.to_str().unwrap()),
            bridge_pid = shell_quote(bridge_pid.to_str().unwrap()),
        );
        write_program(state_dir.join("ssh"), script, 0o755);
        let roads = shell_quote(self.data().to_str().unwrap());
        let to_the_machine = format!(
            "#!/bin/sh\nfor arg; do\n  road={roads}/ssh-$arg/ssh\n  [ -x \"$road\" ] && exec \"$road\" \"$@\"\ndone\necho \"ssh: Could not resolve hostname\" >&2\nexit 255\n"
        );
        write_program(self.data().join("bin/ssh"), to_the_machine, 0o755);
        Road {
            master,
            offline,
            bridge_pid,
        }
    }

    /// Connects `outpost` to this home world under `name` using a local `ssh` shim on the home's PATH.
    pub fn pair_outpost(&self, app: &App, name: &str, outpost: &World) -> PairedOutpost {
        let road = self.lay_road(name, outpost);
        app.send(&AddOutpostMessage {
            name: name.into(),
            destination: name.into(),
            ..AddOutpostMessage::new()
        });
        let listed = app.await_event("outposts_updated", |m: &OutpostsUpdatedMessage| {
            (m.outposts.iter()).any(|o| o.name == name && is_in_sync(o))
        });
        let id = listed
            .outposts
            .iter()
            .find(|o| o.name == name)
            .unwrap()
            .id
            .clone();
        PairedOutpost {
            id,
            name: name.into(),
            road,
        }
    }

    /// The outpost that the data of this home, which has not started yet, is already paired with as `id`. It cannot be
    /// reached before [`PairedOutpost::restore_link`].
    pub fn outpost_paired_before(&self, id: &str, name: &str, outpost: &World) -> PairedOutpost {
        let road = self.lay_road(name, outpost);
        fs::write(&road.offline, "offline").unwrap();
        PairedOutpost {
            id: id.into(),
            name: name.into(),
            road,
        }
    }
}

impl Road {
    /// Has every new connection fail. One that is open goes on.
    pub fn close(&self) {
        fs::write(&self.offline, "offline").unwrap();
        let _ = fs::remove_file(&self.master);
    }
}

impl PairedOutpost {
    /// Has the home find no way to the outpost when it connects the next time.
    pub fn close_road(&self) {
        self.road.close();
    }

    /// Drops the bridge link to the outpost while leaving the outpost daemon running.
    pub fn drop_link(&self, app: &App) {
        self.lose(app, || {
            let pid: i32 = fs::read_to_string(&self.road.bridge_pid)
                .unwrap()
                .trim()
                .parse()
                .unwrap();
            assert_eq!(unsafe { libc::kill(pid, libc::SIGTERM) }, 0);
        });
    }

    pub fn disconnect(&self, app: &App, outpost: &mut World) {
        self.lose(app, || outpost.stop());
    }

    /// Ends the outpost's daemon as [`World::kill`] does. [`PairedOutpost::reconnect`] starts the next one.
    pub fn crash(&self, app: &App, outpost: &mut World) {
        self.lose(app, || outpost.kill());
    }

    /// Closes the road before the link ends, because a home that reconnects to a machine without a daemon starts one
    /// there.
    fn lose(&self, app: &App, end_link: impl FnOnce()) {
        app.take_events::<OutpostsUpdatedMessage>("outposts_updated");
        self.road.close();
        end_link();
        app.await_event("outposts_updated", |m: &OutpostsUpdatedMessage| {
            m.outposts
                .iter()
                .any(|o| o.id == self.id && o.state != OutpostState::Connected)
        });
    }

    /// Waits until the home shows the outpost in sync and `holds` says that the files are as they should be. Changes that
    /// were made in sync can arrive without another word from the home, so make them before the two connect.
    pub fn await_in_sync(&self, app: &App, holds: impl Fn() -> bool) {
        app.await_event("outposts_updated", |m: &OutpostsUpdatedMessage| {
            (m.outposts.iter()).any(|o| o.id == self.id && is_in_sync(o)) && holds()
        });
    }

    pub fn reconnect(&self, app: &App, outpost: &mut World) {
        outpost.start();
        self.restore_link(app);
    }

    pub fn restore_link(&self, app: &App) {
        app.take_events::<OutpostsUpdatedMessage>("outposts_updated");
        let _ = fs::remove_file(&self.road.offline);
        app.send(&RepairOutpostMessage {
            id: self.id.clone(),
            ..RepairOutpostMessage::new()
        });
        app.await_event("outposts_updated", |m: &OutpostsUpdatedMessage| {
            m.outposts
                .iter()
                .any(|o| o.id == self.id && o.state == OutpostState::Connected)
        });
    }
}
