use attn_ui::icon;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TileKind {
    Markdown,
    Browser,
    Seed,
    Notebook,
    Machines,
    Artifact,
    Module,
    Surface,
    Video,
}

impl TileKind {
    pub(crate) fn parse(wire: &str) -> Option<TileKind> {
        Some(match wire {
            "markdown" => TileKind::Markdown,
            crate::browser::KIND => TileKind::Browser,
            "seed" => TileKind::Seed,
            "notebook" => TileKind::Notebook,
            crate::machines::KIND => TileKind::Machines,
            crate::artifact::tile::KIND => TileKind::Artifact,
            crate::module::KIND => TileKind::Module,
            crate::surface::KIND => TileKind::Surface,
            crate::files::player::KIND => TileKind::Video,
            _ => return None,
        })
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            TileKind::Markdown => "Markdown",
            TileKind::Browser => "Browser",
            TileKind::Seed => "Seed",
            TileKind::Notebook => "Editor",
            TileKind::Machines => "Machines",
            TileKind::Artifact => "Artifact",
            TileKind::Module => "Module",
            TileKind::Surface => "Surface",
            TileKind::Video => "Video",
        }
    }

    pub(crate) fn word(self) -> &'static str {
        match self {
            TileKind::Markdown => "DOC",
            TileKind::Browser => "WEB",
            TileKind::Seed => "SEED",
            TileKind::Notebook => "NOTE",
            TileKind::Machines => "MACH",
            TileKind::Artifact => "ART",
            TileKind::Module => "MOD",
            TileKind::Surface => "SRF",
            TileKind::Video => "VIDEO",
        }
    }

    pub(crate) fn icon(self) -> &'static rune::Icon {
        match self {
            TileKind::Markdown => &icon::MARKDOWN,
            TileKind::Browser => &icon::BROWSER,
            TileKind::Seed => &icon::GARDEN,
            TileKind::Notebook => &icon::NOTEBOOK,
            TileKind::Machines => &icon::MACHINES,
            TileKind::Artifact => &icon::ARTIFACT,
            TileKind::Module | TileKind::Surface => &icon::BOARD,
            TileKind::Video => &icon::VIDEO,
        }
    }
}
