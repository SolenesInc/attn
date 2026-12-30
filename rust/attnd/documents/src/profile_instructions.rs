//! What the user wrote for every agent of one profile, beside the general file that all profiles share.

use attn_documents::fsdoc;
use attn_documents::notebook;
use attn_foundation::setting;
use attn_protocol::go_values::PROFILE_INSTRUCTIONS_MAX_BYTES;
use attn_rt::files;
use attn_rt::golang::{filepath, tolerant_text};
use attn_transcript::prompts::LaunchProfileInstructions;

use crate::prelude::*;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;

const SHARED: &str = "shared";
const OWN: &str = "own";

pub fn register(f: &mut Features) {
    f.setting_check(&setting::PROFILE_INSTRUCTIONS, |_, _, value| async move {
        match &value[..] {
            "" | SHARED | OWN => Ok(()),
            _ => Err(format!(
                "invalid {}: {value} (must be {SHARED} or {OWN})",
                setting::PROFILE_INSTRUCTIONS
            )),
        }
    });
}

/// The lines that fit, and whether that leaves any out.
fn fitting(text: &str) -> (&str, bool) {
    let text = text.trim();
    let most = PROFILE_INSTRUCTIONS_MAX_BYTES as usize;
    if text.len() <= most {
        return (text, false);
    }
    let start = &text[..text.floor_char_boundary(most)];
    let whole_lines = start.rfind('\n').map_or(start, |end| &start[..end]);
    (whole_lines.trim_end(), true)
}

#[methods]
impl Daemon {
    pub async fn profile_instructions_file(&self, profile_id: &str) -> Result<String, String> {
        let root = self.notebook_root(profile_id).await?;
        Ok(notebook::profile_instructions_file(&root, profile_id))
    }

    pub async fn has_own_instructions(&self, profile_id: &str) -> bool {
        let status = self.enrollment_status();
        if status.is_outpost() {
            return self.home_has_own_instructions(&status, profile_id);
        }
        let store = self.store.for_profile(profile_id);
        store.setting(&setting::PROFILE_INSTRUCTIONS.key).await == OWN
    }

    /// Empty while the profile has none of its own.
    pub async fn profile_instructions(&self, profile_id: &str) -> LaunchProfileInstructions {
        if !self.has_own_instructions(profile_id).await {
            return LaunchProfileInstructions::default();
        }
        let path = match self.profile_instructions_file(profile_id).await {
            Ok(path) => path,
            Err(err) => {
                self.logf(&format!("instructions of profile {profile_id}: {err}"));
                return LaunchProfileInstructions::default();
            }
        };
        let read = files::outside(move |fs| {
            let store = fsdoc::Store::new(&filepath::dir(&path));
            let name = filepath::base(&path);
            match store.exists(fs, name)? {
                true => store.read(fs, name).map(|(content, _)| content),
                false => Ok(Vec::new()),
            }
        });
        let content = read.await.unwrap_or_else(|err| {
            self.logf(&format!("instructions of profile {profile_id}: {err}"));
            Vec::new()
        });
        let content = tolerant_text(&content);
        let (text, cut) = fitting(&content);
        LaunchProfileInstructions {
            text: text.to_owned(),
            cut,
        }
    }
}
