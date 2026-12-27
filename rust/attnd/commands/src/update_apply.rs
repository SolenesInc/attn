//! Puts a new build in the place of the installed one and starts it, while the daemon that asked for it is down. The old
//! build comes back when the new one does not start.

use attn::go::flag::{Flag, FlagDefault, FlagError, FlagSet};
use attn_foundation::config;
use attn_rt::pausepoint;

use attnd_base::commands::disk;
use attnd_base::commands::update_apply::Apply;
use attnd_base::{errprint, errprintln, pausepoints};

pub fn run(args: &[String]) {
    let apply = parse(args);
    let refused = disk(|fs| config::validate_session_home(fs));
    if let Err(err) = refused {
        errprintln!("{err}");
        std::process::exit(1);
    }
    let applied = apply.execute();
    pausepoint::at_blocking(pausepoints::UPDATE_APPLY_FINISHED);
    if let Err(err) = applied {
        errprintln!("{err}");
        std::process::exit(1);
    }
}

fn parse(args: &[String]) -> Apply {
    let text = |name| Flag {
        name,
        default: FlagDefault::String(""),
        usage: "",
    };
    let mut flags = FlagSet::new(
        "_update-apply",
        &[
            text("run"),
            text("kind"),
            text("dir"),
            text("root"),
            text("instance"),
            Flag {
                name: "staged",
                default: FlagDefault::Bool(false),
                usage: "",
            },
            Flag {
                usage: "ignored: an older daemon still passes the installed app shell",
                ..text("app")
            },
        ],
    );
    if let Err(err) = flags.parse(args) {
        errprint!("{}", flags.output());
        std::process::exit(if err == FlagError::Help { 0 } else { 2 });
    }
    let value = |name| flags.string(name).to_string();
    Apply {
        run: value("run"),
        kind: value("kind"),
        dir: value("dir"),
        root: value("root"),
        instance: value("instance"),
        data_dir: config::data_dir(),
        staged: flags.bool("staged"),
    }
}
