//! What each feature offers to the others. The program connects each interface to the feature that implements it.

pub mod agents;
pub mod asks;
pub mod conversations;
pub mod crew;
pub mod daemon;
pub mod delegation;
pub mod desktops_files;
pub mod documents;
pub mod garden;
pub mod home;
pub mod machines;
pub mod modules;
pub mod monitor;
pub mod phones;
pub mod plugins;
pub mod repositories;
pub mod sessions;
pub mod terminals;

use std::sync::OnceLock;

pub struct Interfaces {
    pub agents: agents::AgentsInterfaceTable,
    pub asks: asks::AsksInterfaceTable,
    pub conversations: conversations::ConversationsInterfaceTable,
    pub crew: crew::CrewInterfaceTable,
    pub daemon: daemon::DaemonInterfaceTable,
    pub delegation: delegation::DelegationInterfaceTable,
    pub desktops_files: desktops_files::DesktopsFilesInterfaceTable,
    pub documents: documents::DocumentsInterfaceTable,
    pub garden: garden::GardenInterfaceTable,
    pub home: home::HomeInterfaceTable,
    pub machines: machines::MachinesInterfaceTable,
    pub modules: modules::ModulesInterfaceTable,
    pub monitor: monitor::MonitorInterfaceTable,
    pub phones: phones::PhonesInterfaceTable,
    pub plugins: plugins::PluginsInterfaceTable,
    pub repositories: repositories::RepositoriesInterfaceTable,
    pub sessions: sessions::SessionsInterfaceTable,
    pub terminals: terminals::TerminalsInterfaceTable,
}

static CONNECTED: OnceLock<Interfaces> = OnceLock::new();

/// The program calls it once, before anything else.
pub fn connect(interfaces: Interfaces) {
    let first = CONNECTED.set(interfaces).is_ok();
    assert!(first, "the interfaces are connected twice");
}

pub(crate) fn connected() -> &'static Interfaces {
    CONNECTED
        .get()
        .expect("the program connects the interfaces first")
}
