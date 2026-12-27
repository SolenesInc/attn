use attn_protocol::CrewMember;

/// The member as it is now, and whether another change came before the one that was asked for.
pub struct SetMember {
    pub member: CrewMember,
    pub conflict: bool,
}
