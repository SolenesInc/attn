use rune::{El, Picked};

/// Who drew what a tile shows at a point: its script, or the host in a part of its own, which acts
/// for the person.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DrawnBy {
    Script,
    Host,
}

impl DrawnBy {
    /// Who drew the element at a point: nobody here for one outside what a script's screen draws.
    pub fn of(picked: &Picked) -> Option<DrawnBy> {
        picked.data::<DrawnBy>().copied()
    }
}

/// A part that the host draws inside a script's screen.
pub struct HostDrawn(El);

impl From<El> for HostDrawn {
    fn from(part: El) -> HostDrawn {
        HostDrawn(part.data(DrawnBy::Host))
    }
}

impl HostDrawn {
    pub(crate) fn into_el(self) -> El {
        self.0
    }
}
