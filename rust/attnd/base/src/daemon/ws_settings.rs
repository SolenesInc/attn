use attn_foundation::setting;

pub fn setting_shapes_crew_launch(key: &str) -> bool {
    setting::DEFAULT_TERMINAL_MODEL.matches(key) || setting::DEFAULT_TERMINAL_EFFORT.matches(key)
}
