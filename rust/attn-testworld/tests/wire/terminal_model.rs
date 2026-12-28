use attn_testworld::{CLAUDE, World};

const LONG_CONTEXT: &str = "claude-fable-fake[1m]";
const OPUS: &str = "claude-opus-fake";

#[test]
fn a_claude_terminal_shows_the_model_that_it_goes_over_to_and_reloads_with_it() {
    let mut w = World::new(&[CLAUDE]);
    w.set_claude_default(LONG_CONTEXT);
    let app = w.app();
    let session = w.spawn(&app, CLAUDE, &w.path("repo"), |spawn| {
        spawn.model = Some(OPUS.into());
    });
    assert_eq!(w.launched(&session).flag("--model"), Some(OPUS));
    app.await_session(&session, |shown| shown.model.as_deref() == Some(OPUS));

    app.type_line(&session, &format!("/model {LONG_CONTEXT}"));
    app.await_session(&session, |shown| {
        shown.model.as_deref() == Some(LONG_CONTEXT)
    });

    app.reload(&session);
    assert_eq!(w.launched(&session).flag("--model"), Some(LONG_CONTEXT));

    app.type_line(&session, "/model opus[1m]");
    let opus = format!("{OPUS}[1m]");
    app.await_session(&session, |shown| shown.model.as_deref() == Some(&*opus));

    app.type_line(&session, "/model sonnet");
    app.await_session(&session, |shown| {
        shown.model.as_deref() == Some("claude-sonnet-fake")
    });
}
