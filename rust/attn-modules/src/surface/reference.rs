const REFERENCE: &str = include_str!("../../../../internal/surface/reference.md");
const GUIDE: &str = include_str!("../../../../internal/surface/guide.md");

/// The kinds of node attn draws, with their props and events, as a program's author reads them.
pub fn reference() -> &'static str {
    REFERENCE
}

/// The guide for agents and scripts that open a surface outside a module.
pub fn guide() -> String {
    format!("{GUIDE}\n{REFERENCE}")
}
