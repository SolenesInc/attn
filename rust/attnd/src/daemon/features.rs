#[cfg(debug_assertions)]
pub(crate) mod registered;

use attnd_state::daemon::features::Features;

/// Every feature, each named once. Rules for one event run in this order.
pub fn all() -> Features {
    let mut f = Features::default();
    attnd_daemon::register(&mut f);
    attnd_terminals::register(&mut f);
    attnd_sessions::register(&mut f);
    attnd_conversations::register(&mut f);
    attnd_monitor::register(&mut f);
    attnd_agents::register(&mut f);
    attnd_plugins::register(&mut f);
    attnd_repositories::register(&mut f);
    attnd_machines::register(&mut f);
    attnd_garden::serving::register(&mut f);
    attnd_asks::register(&mut f);
    attnd_documents::register(&mut f);
    attnd_modules::register(&mut f);
    attnd_desktops_files::register(&mut f);
    attnd_crew::register(&mut f);
    attnd_delegation::register(&mut f);
    attnd_phones::register(&mut f);
    attnd_home::register(&mut f);
    f.commands.account_for(attn_protocol::COMMANDS);
    f
}
