pub mod code_nav;
pub mod files;
pub mod fs_watch;

#[macro_export]
/// Registers a command that `run_profile_action` answers, with the check of its scope. A refusal of it is an answer of the
/// same shape.
macro_rules! profile_action {
    ($f:expr, $handler:path, $recovery:ident, |$d:ident, $profile:ident, $m:ident: $message:ty| $check:expr) => {
        $f.commands.app(
            $handler,
            attn_rt::receive::Holds,
            attn_rt::receive::within_profile(
                |$d: &attnd_state::daemon::Daemon, $profile, $m: &$message| Box::pin($check),
            ),
            attn_rt::receive::Recovery::$recovery,
            attn_rt::receive::Rules {
                refuses: Some(|d, client, m: &$message, refusal| {
                    d.refuse_profile_action(client, &m.cmd, &m.request_id, refusal)
                }),
                ..attn_rt::receive::Rules::default()
            },
        )
    };
}
