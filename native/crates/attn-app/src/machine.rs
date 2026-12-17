use std::borrow::Cow;
use std::collections::BTreeMap;

use attn_client::{AppMachine, Facts, Reach};
use attn_protocol::OutpostInfo;

pub(crate) fn this_machine() -> &'static str {
    if rune::KeyPlatform::current() == rune::KeyPlatform::Mac {
        "this Mac"
    } else {
        "this machine"
    }
}

pub(crate) fn this_machine_title() -> &'static str {
    if rune::KeyPlatform::current() == rune::KeyPlatform::Mac {
        "This Mac"
    } else {
        "This machine"
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Machines<'a> {
    pub(crate) outposts: &'a [OutpostInfo],
    pub(crate) app: &'a AppMachine,
    pub(crate) home_name: &'a str,
}

impl<'a> Machines<'a> {
    pub(crate) fn of(facts: &'a Facts) -> Machines<'a> {
        Machines {
            outposts: &facts.outposts,
            app: &facts.machine,
            home_name: &facts.home_name,
        }
    }

    pub(crate) fn on_app_machine(&self, host: Option<&str>) -> bool {
        match host.filter(|h| !h.is_empty()) {
            None => self.app.home.is_none(),
            Some(host) => host == self.app.id,
        }
    }

    pub(crate) fn app_host(&self) -> Option<String> {
        self.app.home.as_ref().map(|_| self.app.id.clone())
    }

    pub(crate) fn away(&self, host: Option<&str>) -> Option<String> {
        if self.on_app_machine(host) {
            return None;
        }
        Some(match host.filter(|h| !h.is_empty()) {
            None => self.app.home.clone().unwrap_or_default(),
            Some(host) => crate::desktop::outpost_name(host, self.outposts),
        })
    }

    pub(crate) fn name(&self, host: Option<&str>) -> String {
        self.away(host)
            .unwrap_or_else(|| this_machine_title().to_owned())
    }

    pub(crate) fn place(&self, host: Option<&str>) -> String {
        self.away(host).unwrap_or_else(|| this_machine().to_owned())
    }

    pub(crate) fn home_place(&self) -> String {
        self.away(None).unwrap_or_else(|| "this machine".to_owned())
    }

    pub(crate) fn several(&self) -> bool {
        !self.outposts.is_empty() || self.app.home.is_some()
    }

    pub(crate) fn refuse_open(&self, path: &str, host: Option<&str>) -> Option<String> {
        self.away(host).map(|name| {
            format!("{path} is on {name}; opening files on another machine isn't supported yet")
        })
    }
}

/// The settings about the machine the app runs on, which that machine's own daemon keeps.
const OWN_SETTINGS: [&str; 5] = [
    crate::quick_capture::shortcut::SETTING,
    crate::settings::EDITOR,
    crate::settings::EDITOR_IN_TERMINAL,
    crate::settings::BROUT_STATE,
    crate::settings::CHROMIUM_ENGINE,
];

pub(crate) fn reach(facts: &Facts, key: &str) -> Reach {
    if facts.machine.home.is_some() && OWN_SETTINGS.contains(&key) {
        Reach::Machine
    } else {
        Reach::Home
    }
}

pub(crate) fn heard(facts: &Facts, key: &str) -> bool {
    match reach(facts, key) {
        Reach::Machine => facts.machine.connected,
        Reach::Home => facts.connection == attn_client::Connection::Connected,
    }
}

pub(crate) fn settings(facts: &Facts) -> Cow<'_, BTreeMap<String, String>> {
    if facts.machine.home.is_none() {
        return Cow::Borrowed(&facts.settings);
    }
    let mut settings = (*facts.settings).clone();
    for key in OWN_SETTINGS {
        match facts.machine.settings.get(key) {
            Some(value) => settings.insert(key.to_owned(), value.clone()),
            None => settings.remove(key),
        };
    }
    Cow::Owned(settings)
}

pub(crate) fn send_setting(
    state: &crate::State,
    key: &str,
    command: &attn_protocol::SetSettingMessage,
) -> Result<(), attn_client::NotConnected> {
    match reach(&state.facts, key) {
        Reach::Machine => state.terminals.links.machine.send(command),
        Reach::Home => state.daemon.send(command),
    }
}
