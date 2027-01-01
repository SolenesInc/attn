//! The methods that this crate and those below it give to types of other crates.

pub(crate) use attnd_api::interfaces::{
    agents::AgentsInterface as _, asks::AsksInterface as _,
    conversations::ConversationsInterface as _, crew::CrewInterface as _,
    daemon::DaemonInterface as _, delegation::DelegationInterface as _,
    desktops_files::DesktopsFilesInterface as _, garden::GardenInterface as _,
    home::HomeInterface as _, machines::MachinesInterface as _, modules::ModulesInterface as _,
    monitor::MonitorInterface as _, sessions::SessionsInterface as _,
    terminals::TerminalsInterface as _,
};
pub(crate) use attnd_api::prelude::*;

pub(crate) use crate::awaited::DaemonMethods as _;
pub(crate) use crate::home_gateway::{
    DaemonMethods as _, HomeGatewayConnsMethods as _, HomeGatewayPhoneMethods as _,
    PhoneConnMethods as _,
};
pub(crate) use crate::home_gateway_artifacts::DaemonMethods as _;
pub(crate) use crate::home_gateway_asks::DaemonMethods as _;
pub(crate) use crate::home_gateway_card_commands::DaemonMethods as _;
pub(crate) use crate::home_gateway_card_data::DaemonMethods as _;
pub(crate) use crate::home_gateway_cards::DaemonMethods as _;
pub(crate) use crate::home_gateway_chat::PhoneConnMethods as _;
pub(crate) use crate::home_gateway_drafts::DaemonMethods as _;
pub(crate) use crate::home_gateway_garden::DaemonMethods as _;
pub(crate) use crate::home_gateway_queue::DaemonMethods as _;
pub(crate) use crate::home_gateway_surfaces::DaemonMethods as _;
pub(crate) use crate::home_gateway_terminal::DaemonMethods as _;
pub(crate) use crate::home_gateway_watches::PhoneWatchesMethods as _;
pub(crate) use crate::module_facts::DaemonMethods as _;
pub(crate) use crate::pairing::DaemonMethods as _;
pub(crate) use crate::phone_push::PhonePushesMethods as _;
pub(crate) use crate::phone_push_fit::PushNoteMethods as _;
pub(crate) use crate::phone_push_note::DaemonMethods as _;
pub(crate) use crate::phone_push_rules::DaemonMethods as _;
