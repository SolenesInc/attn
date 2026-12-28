/// Texts under one folder, by the path below it, in the order of their paths.
#[derive(Clone, Debug)]
pub struct Files(Vec<(&'static str, &'static [u8])>);

static CONTENT: &[(&str, &[u8])] = include!(concat!(env!("OUT_DIR"), "/content.rs"));

impl Files {
    pub fn new(mut files: Vec<(&'static str, &'static [u8])>) -> Files {
        files.sort();
        Files(files)
    }

    pub fn read(&self, path: &str) -> Option<&'static [u8]> {
        let at = self.0.binary_search_by_key(&path, |(name, _)| name).ok()?;
        Some(self.0[at].1)
    }

    pub fn iter(&self) -> impl Iterator<Item = (&'static str, &'static [u8])> {
        self.0.iter().copied()
    }

    pub fn as_slice(&self) -> &[(&'static str, &'static [u8])] {
        &self.0
    }

    pub(super) fn below(folder: &str) -> Files {
        Files::named(|path| path.strip_prefix(folder)?.strip_prefix('/'))
    }

    /// The files that have a name here, by that name.
    pub(super) fn named(name: impl Fn(&'static str) -> Option<&'static str>) -> Files {
        let named = |(path, text): &(&'static str, &'static [u8])| Some((name(path)?, *text));
        Files::new(CONTENT.iter().filter_map(named).collect())
    }
}

/// Every file that Go embeds, named from internal/prompts.
pub fn files() -> Files {
    Files::new(CONTENT.to_vec())
}
