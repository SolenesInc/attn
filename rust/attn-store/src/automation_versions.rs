/// Where an automation's own rows are, each by `definition_id`.
pub(crate) const AUTOMATION_DEFINITION_TABLES: [&str; 6] = [
    "automation_continuity_bindings",
    "automation_definition_versions",
    "automation_guard_checks",
    "automation_occurrences",
    "automation_provider_cursors",
    "automation_review_request_edges",
];
