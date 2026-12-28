//! The methods that this crate and those below it give to types of other crates.

pub(crate) use attnd_api::interfaces::{
    asks::AsksInterface as _, conversations::ConversationsInterface as _, crew::CrewInterface as _,
    daemon::DaemonInterface as _, delegation::DelegationInterface as _,
    desktops_files::DesktopsFilesInterface as _, garden::GardenInterface as _,
    machines::MachinesInterface as _, modules::ModulesInterface as _,
    monitor::MonitorInterface as _, plugins::PluginsInterface as _,
    sessions::SessionsInterface as _, terminals::TerminalsInterface as _,
};
pub(crate) use attnd_api::prelude::*;

pub(crate) use crate::agent_attachment::DaemonMethods as _;
pub(crate) use crate::agent_credential::DaemonMethods as _;
pub(crate) use crate::agent_inbox::DaemonMethods as _;
pub(crate) use crate::agent_msg::DaemonMethods as _;
pub(crate) use crate::agent_peek::DaemonMethods as _;
pub(crate) use crate::agent_script::DaemonMethods as _;
pub(crate) use crate::agent_skills::DaemonMethods as _;
pub(crate) use crate::agent_tools::DaemonMethods as _;
pub(crate) use crate::agent_turn::DaemonMethods as _;
pub(crate) use crate::approval_rules::DaemonMethods as _;
pub(crate) use crate::attn_stack::DaemonMethods as _;
pub(crate) use crate::chat_agents::DaemonMethods as _;
pub(crate) use crate::chat_go_back::DaemonMethods as _;
pub(crate) use crate::chat_switch::DaemonMethods as _;
pub(crate) use crate::chat_talk::DaemonMethods as _;
pub(crate) use crate::chat_watch::DaemonMethods as _;
pub(crate) use crate::courier::DaemonMethods as _;
pub(crate) use crate::external_mcp::DaemonMethods as _;
pub(crate) use crate::inbox::DaemonMethods as _;
pub(crate) use crate::inbox_delivery::{DaemonMethods as _, DoorbellMethods as _};
pub(crate) use crate::inbox_from::DaemonMethods as _;
pub(crate) use crate::inbox_paste::DaemonMethods as _;
pub(crate) use crate::inbox_start_cause::DaemonMethods as _;
pub(crate) use crate::returned_input::DaemonMethods as _;
pub(crate) use crate::tender_resume::{
    DaemonMethods as _, TenderResumeMethods as _, TenderResumesMethods as _,
};
pub(crate) use crate::worker_reopen::DaemonMethods as _;
