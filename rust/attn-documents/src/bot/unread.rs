use attn_foundation::textdiff;

use super::{Maker, Version};

/// What others changed in a bot's instructions since the version that its agent last had.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Unread {
    /// One Revert by the user of the bot's own last change, with nothing else changed by others.
    pub reverted: bool,
    /// A change whose lines cannot be told, as attn no longer keeps the version that the agent last had.
    pub unlisted: bool,
    pub removed: Vec<String>,
    pub added: Vec<String>,
    /// The version that the newest change by others made.
    pub newest: i64,
}

impl Version {
    fn is_made_by_other(&self) -> bool {
        matches!(self.made_by, Some(Maker::User | Maker::Agent))
    }
}

/// What to tell an agent that last had version `had` of the instructions. `kept` are the versions of the instructions
/// that attn keeps, oldest first.
pub fn unread_change(kept: &[Version], had: i64) -> Option<Unread> {
    let since = kept.iter().position(|version| version.version > had)?;
    let (read, later) = kept.split_at(since);
    let others = later.iter().rfind(|version| version.is_made_by_other());
    let newest_by_others = others.map_or(0, |version| version.version);
    if since == 0 && (had > 0 || later[0].version > 1) {
        return others.map(|_| Unread {
            unlisted: true,
            newest: newest_by_others,
            ..Unread::default()
        });
    }
    let read = read.last();
    let mut versions = vec![textdiff::Version {
        text: read.map_or("", |version| &version.text),
        own: true,
    }];
    versions.extend(later.iter().map(|version| textdiff::Version {
        text: &version.text,
        own: !version.is_made_by_other(),
    }));
    let (removed, added) = textdiff::standing(&versions);
    if removed.is_empty() && added.is_empty() {
        return None;
    }
    let (newest, before) = later.split_last()?;
    let undone = before.last().or(read);
    let reverted = newest.made_by == Some(Maker::User)
        && newest.restored_from.is_some()
        && undone.is_some_and(|undone| undone.made_by == Some(Maker::Bot))
        && !before.iter().any(Version::is_made_by_other);
    let owned = |lines: Vec<&str>| lines.into_iter().map(str::to_owned).collect();
    Some(Unread {
        reverted,
        unlisted: false,
        removed: owned(removed),
        added: owned(added),
        newest: newest_by_others,
    })
}
