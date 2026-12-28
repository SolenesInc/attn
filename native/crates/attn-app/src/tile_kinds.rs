use attn_protocol::go_values::PLAYER_FILE_TYPES;
use attn_ui::icon;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum TileKind {
    Markdown,
    Browser,
    Seed,
    Notebook,
    Machines,
    Artifact,
    Module,
    Surface,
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
        }
    }
}

/// How a tile is marked wherever attn lists it: as its kind, or as the recording that a module's
/// screen shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Mark {
    Kind(TileKind),
    Recording,
}

impl Mark {
    pub(crate) fn of(kind: &str, params: &str) -> Option<Mark> {
        let kind = TileKind::parse(kind)?;
        let recording = kind == TileKind::Module
            && crate::module::file_shown(params).is_some_and(|path| is_recording(&path));
        Some(match recording {
            true => Mark::Recording,
            false => Mark::Kind(kind),
        })
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Mark::Kind(kind) => kind.label(),
            Mark::Recording => "Video",
        }
    }

    pub(crate) fn word(self) -> &'static str {
        match self {
            Mark::Kind(kind) => kind.word(),
            Mark::Recording => "VIDEO",
        }
    }

    pub(crate) fn icon(self) -> &'static rune::Icon {
        match self {
            Mark::Kind(kind) => kind.icon(),
            Mark::Recording => &icon::VIDEO,
        }
    }
}

pub(crate) fn is_recording(path: &str) -> bool {
    crate::markdown::links::is_one_of(path, PLAYER_FILE_TYPES)
}
