use attn_foundation::machinename::HOME_NAME;
use attn_rt::golang::text::to_lower;

pub const HERE: &str = "here";

pub const AUTO: &str = "auto";

/// The machines that share a name of a group.
#[derive(Clone, Debug, Default)]
pub struct MachineGroup {
    /// The name as the first of them has it.
    pub text: String,
    pub hosts: Vec<String>,
}

/// Whether delegation routing gives the name a meaning of its own.
pub fn reserved_routing_name(name: &str) -> bool {
    [HERE, AUTO, HOME_NAME].contains(&to_lower(name.trim()).as_str())
}
