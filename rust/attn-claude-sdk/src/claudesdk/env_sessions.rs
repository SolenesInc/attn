use super::{Environ, Options};

pub(super) fn env_claude_code_enable_sdk_file_checkpointing(o: &Options, e: &mut Environ) {
    if o.enable_file_checkpointing.unwrap_or(false) {
        e.set("CLAUDE_CODE_ENABLE_SDK_FILE_CHECKPOINTING", "true");
    }
}
