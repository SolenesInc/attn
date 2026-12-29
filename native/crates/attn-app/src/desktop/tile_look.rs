use attn_ui::Tokens;
use rune::{Color, Curve, Easing, El, Shadow, el};

/// How strongly an inactive agent's body is veiled, and more lightly while zoom gives the
/// active tile most of the row.
const VEIL: f32 = 0.42;
const ZOOMED_VEIL: f32 = 0.28;
/// How strongly the content of a tile whose machine is away is veiled, active or not, in place of
/// the veil or the fade of an inactive tile.
const AWAY_VEIL: f32 = 0.5;
/// How a tile that is not an agent fades while another tile is active, and less while zoom
/// gives the active tile most of the row.
const FADED: f32 = 0.58;
const ZOOMED_FADED: f32 = 0.72;
/// The tile being dragged.
const DRAGGED: f32 = 0.5;
const FADE_SECONDS: f32 = 0.12;
const SUBLINE_DIMMED: f32 = 0.7;
/// A 13 px mark box, with its 2 px border outside it.
const MARK_PX: f32 = 15.0;
const MARK_LINE_PX: f32 = 2.0;
/// The share of the primary text colour the spotlit header mixes into the elevated surface.
const HEADER_LIFT: f32 = 0.08;
/// An agent header's light from the top: the primary text colour's share at its top and bottom,
/// over a white sheen that fades out. Not the brand: an orange brand washed this thin reads
/// brown. In attn's scheme these draw within 2/255 of its grey brand at 0.11 and 0.03.
const HEADER_LIGHT: (f32, f32) = (0.07, 0.02);
const HEADER_SHEEN: f32 = 0.05;
/// The light line along an agent header's top edge.
const HEADER_TOP_LINE: f32 = 0.05;
/// The primary text colour's share of the surface under the hover actions.
const HEADER_FADE: f32 = 0.045;

/// The app setting that keeps the chosen style.
const STYLE_PREF: &str = "attn.workspace.selectionStyle";
/// The app setting that keeps the tile look of every desktop but Home.
const LOOK_PREF: &str = "attn.workspace.tileLook";
/// Island tiles sit this far apart and as far from the tile area's edges.
pub(super) const ISLAND_GAP: f32 = 8.0;
/// The rail down the active tile's left edge.
const RAIL_PX: f32 = 3.0;
/// How Arrange mode dims every tile but the one it arranges: a veil over its body, and its
/// header faded.
const ARRANGING_VEIL: f32 = 0.5;
const ARRANGING_HEADER: f32 = 0.55;
/// The dashed outline of the tile Arrange mode arranges, and the glow inside it.
const OUTLINE_PX: f32 = 2.0;
const OUTLINE_DASH: (f32, f32) = (8.0, 5.0);
const OUTLINE_GLOW: (f32, f32) = (4.0, 0.18);

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum FocusStyle {
    Dim,
    Rail,
    Spotlight,
}

impl FocusStyle {
    pub const ALL: [FocusStyle; 3] = [FocusStyle::Dim, FocusStyle::Rail, FocusStyle::Spotlight];

    pub fn name(self) -> &'static str {
        match self {
            FocusStyle::Dim => "dim",
            FocusStyle::Rail => "rail",
            FocusStyle::Spotlight => "spotlight",
        }
    }

    pub(crate) fn chosen() -> FocusStyle {
        match crate::frame::pref_string(STYLE_PREF).as_deref() {
            Some("dim") => FocusStyle::Dim,
            Some("rail") => FocusStyle::Rail,
            _ => FocusStyle::Spotlight,
        }
    }

    pub(crate) fn choose(self) {
        crate::frame::set_pref_string(STYLE_PREF, self.name());
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum TileLook {
    Islands,
    Flush,
}

impl TileLook {
    pub const ALL: [TileLook; 2] = [TileLook::Islands, TileLook::Flush];

    pub fn name(self) -> &'static str {
        match self {
            TileLook::Islands => "islands",
            TileLook::Flush => "flush",
        }
    }

    pub(crate) fn chosen() -> TileLook {
        match crate::frame::pref_string(LOOK_PREF).as_deref() {
            Some("islands") => TileLook::Islands,
            _ => TileLook::Flush,
        }
    }

    pub(crate) fn choose(self) {
        crate::frame::set_pref_string(LOOK_PREF, self.name());
    }

    pub(super) fn on(
        desktop: &attn_client::Desktop,
        settings: &std::collections::BTreeMap<String, String>,
    ) -> TileLook {
        Self::of(
            desktop.is_home(),
            crate::home::desktop_enabled(settings),
            Self::chosen(),
        )
    }

    pub(super) fn of(home: bool, shown: bool, chosen: TileLook) -> TileLook {
        match (shown, home) {
            (false, _) => TileLook::Flush,
            (true, true) => TileLook::Islands,
            (true, false) => chosen,
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct Screen {
    pub islands: bool,
    pub marking: Option<FocusStyle>,
    pub zoomed: bool,
    pub focus: bool,
    pub lone: bool,
    pub arranging: bool,
}

impl Screen {
    pub(super) fn backdrop(&self, t: &Tokens) -> Color {
        if self.islands {
            island_ground(t)
        } else {
            t.bg_tile
        }
    }

    pub(super) fn place(&self, [x, y, w, h]: [f32; 4]) -> [f32; 4] {
        if !self.islands {
            return [x, y, w, h];
        }
        let inset = ISLAND_GAP / 2.0;
        [
            x + inset,
            y + inset,
            (w - ISLAND_GAP).max(0.0),
            (h - ISLAND_GAP).max(0.0),
        ]
    }
}

pub(super) struct Look {
    active: bool,
    agent: bool,
    dragged: bool,
    away: bool,
    screen: Screen,
}

/// The veil over the content of a tile whose machine is away. It lies in the content, so the tile's
/// header and the strip that says why stay at full strength.
pub(crate) fn away_veil(tile: &str, t: &Tokens) -> El {
    el().key(format!("tile.{tile}.away"))
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .inert()
        .fill(t.bg_tile)
        .opacity(AWAY_VEIL)
}

impl Look {
    pub(super) fn of(agent: bool, active: bool, dragged: bool, away: bool, screen: Screen) -> Look {
        Look {
            active: active || screen.lone,
            agent,
            dragged,
            away,
            screen,
        }
    }

    fn marked(&self) -> Option<FocusStyle> {
        let style = self.screen.marking.filter(|_| self.active)?;
        Some(if self.screen.islands {
            FocusStyle::Dim
        } else {
            style
        })
    }

    fn spotlit(&self) -> bool {
        self.marked() == Some(FocusStyle::Spotlight)
    }

    fn reads_in_full(&self) -> bool {
        match self.marked() {
            Some(FocusStyle::Spotlight | FocusStyle::Rail) => true,
            Some(FocusStyle::Dim) => self.screen.islands,
            None => false,
        }
    }

    fn dimmed(&self) -> bool {
        (self.agent || self.screen.islands) && !self.active && !self.dragged && !self.away
    }

    pub(super) fn frame(&self, tile: El, t: &Tokens) -> El {
        let opacity = if self.dragged {
            DRAGGED
        } else if !self.agent
            && !self.away
            && !self.screen.islands
            && !self.active
            && !self.screen.arranging
        {
            if self.screen.zoomed {
                ZOOMED_FADED
            } else {
                FADED
            }
        } else {
            1.0
        };
        let tile = tile.opacity(opacity).opacity_motion(fade());
        let tile = if self.screen.islands {
            attn_ui::system::rounded(tile.fill(t.bg_tile), ISLAND_RADIUS)
        } else {
            tile
        };
        let tile = if self.spotlit() {
            tile.paint_order(1)
                .box_shadow(Shadow {
                    y: 10.0,
                    blur: 26.0,
                    color: t.shadow.alpha(0.42),
                    ..Shadow::default()
                })
                .box_shadow(Shadow {
                    spread: 1.0,
                    color: t.highlight.alpha(0.09),
                    inset: true,
                    ..Shadow::default()
                })
        } else {
            tile
        };
        if !self.screen.focus {
            return tile;
        }
        let tile = tile.box_shadow(Shadow {
            spread: 1.0,
            color: t.brand.alpha(0.08),
            ..Shadow::default()
        });
        if self.screen.islands {
            tile
        } else {
            tile.border(1.0, focus_ink(t))
        }
    }

    pub(super) fn edge(&self, key: &str, t: &Tokens) -> Option<El> {
        if !self.screen.islands {
            return None;
        }
        let ink = if self.screen.focus {
            focus_ink(t)
        } else if self.marked().is_some() {
            t.border_hover
        } else {
            attn_ui::system::ListRow::well_edge(t)
        };
        let edge = el()
            .key(format!("{key}.edge"))
            .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
            .paint_order(4)
            .inert()
            .border(1.0, ink);
        Some(attn_ui::system::rounded(edge, ISLAND_RADIUS))
    }

    fn arranged_around(&self) -> bool {
        self.screen.arranging && !self.active && !self.dragged
    }

    pub(super) fn veil(&self, key: &str, below: f32, t: &Tokens) -> Option<El> {
        let strength = match (self.arranged_around(), self.dimmed(), self.screen.zoomed) {
            (true, ..) => ARRANGING_VEIL,
            (false, false, _) => 0.0,
            (false, true, false) => VEIL,
            (false, true, true) => ZOOMED_VEIL,
        };
        (self.agent || self.screen.islands || self.screen.arranging).then(|| {
            el().key(format!("{key}.veil"))
                .pin(Some(0.0), Some(below), Some(0.0), Some(0.0))
                .paint_order(1)
                .inert()
                .fill(t.bg_tile)
                .opacity(strength)
                .opacity_motion(fade())
        })
    }

    pub(super) fn outline(&self, key: &str, t: &Tokens) -> Option<El> {
        (self.screen.arranging && self.active).then(|| {
            let (dash, gap) = OUTLINE_DASH;
            let (glow, alpha) = OUTLINE_GLOW;
            let outline = el()
                .key(format!("{key}.arranging"))
                .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                .paint_order(3)
                .inert()
                .border(OUTLINE_PX, t.brand)
                .border_dash(dash, gap)
                .box_shadow(Shadow {
                    spread: glow,
                    color: t.brand.alpha(alpha),
                    inset: true,
                    ..Shadow::default()
                });
            if self.screen.islands {
                attn_ui::system::rounded(outline, ISLAND_RADIUS)
            } else {
                outline
            }
        })
    }

    pub(super) fn marks(&self, key: &str, t: &Tokens) -> Vec<El> {
        let line = |name: &str, el: El| {
            el.key(format!("{key}.{name}"))
                .paint_order(2)
                .inert()
                .fill(t.brand)
        };
        let (start, end) = (Some(0.0), Some(0.0));
        match self.marked() {
            None | Some(FocusStyle::Dim) => Vec::new(),
            Some(FocusStyle::Rail) => {
                vec![line("rail", el().pin(start, start, None, end).w(RAIL_PX))]
            }
            Some(FocusStyle::Spotlight) => vec![
                line(
                    "spotlight.top",
                    el().pin(start, start, None, None)
                        .w(MARK_PX)
                        .h(MARK_LINE_PX),
                ),
                line(
                    "spotlight.left",
                    el().pin(start, start, None, None)
                        .w(MARK_LINE_PX)
                        .h(MARK_PX),
                ),
                line(
                    "spotlight.bottom",
                    el().pin(None, None, end, end).w(MARK_PX).h(MARK_LINE_PX),
                ),
                line(
                    "spotlight.right",
                    el().pin(None, None, end, end).w(MARK_LINE_PX).h(MARK_PX),
                ),
            ],
        }
    }

    pub(super) fn title(&self, t: &Tokens) -> Color {
        if self.reads_in_full() || (self.agent && !self.dimmed()) {
            t.text_primary
        } else {
            t.text_secondary
        }
    }

    pub(super) fn subline_opacity(&self) -> f32 {
        if self.dimmed() { SUBLINE_DIMMED } else { 1.0 }
    }

    pub(super) fn header(&self, header: El, t: &Tokens) -> El {
        let header = if self.screen.islands {
            header
        } else {
            header.border_sides([0.0, 0.0, 1.0, 0.0], t.border)
        };
        let header = match self.header_fill(t) {
            Some(fill) => header.fill(fill),
            None if self.agent => header.gradient(
                agent_header(HEADER_LIGHT.0, HEADER_SHEEN, t),
                self.header_foot(t),
            ),
            None => header.fill(t.bg_elevated),
        };
        let header = if self.arranged_around() {
            header.opacity(ARRANGING_HEADER).opacity_motion(fade())
        } else {
            header
        };
        if !self.agent {
            return header;
        }
        header.child(
            el().pin(Some(0.0), Some(0.0), Some(0.0), None)
                .h(1.0)
                .inert()
                .fill(t.highlight.alpha(HEADER_TOP_LINE)),
        )
    }

    pub(super) fn header_under(&self, t: &Tokens) -> Color {
        self.header_fill(t).unwrap_or_else(|| {
            if self.agent {
                attn_ui::colors::mix_srgb(t.bg_tile, t.text_primary, HEADER_FADE)
            } else {
                t.bg_elevated
            }
        })
    }

    /// The header's colour at its foot.
    pub(super) fn header_foot(&self, t: &Tokens) -> Color {
        match self.header_fill(t) {
            Some(fill) => fill,
            None if self.agent => agent_header(HEADER_LIGHT.1, 0.0, t),
            None => t.bg_elevated,
        }
    }

    fn header_fill(&self, t: &Tokens) -> Option<Color> {
        self.spotlit()
            .then(|| attn_ui::colors::mix_srgb(t.bg_elevated, t.text_primary, HEADER_LIFT))
    }
}

fn agent_header(share: f32, sheen: f32, t: &Tokens) -> Color {
    let sheened = attn_ui::colors::mix_srgb(t.bg_tile, t.highlight, sheen);
    attn_ui::colors::mix_srgb(sheened, t.text_primary, share)
}

/// Island tiles round like the sidebar's well, so the two read as one family.
const ISLAND_RADIUS: attn_ui::system::Radius = attn_ui::system::Radius::Panel;

fn island_ground(t: &Tokens) -> Color {
    t.bg_panel
}

pub(super) fn island_area(area: El, t: &Tokens) -> El {
    attn_ui::blocks::island_area(area, ISLAND_GAP / 2.0, island_ground(t))
}

fn focus_ink(t: &Tokens) -> Color {
    t.brand.alpha(0.28)
}

fn fade() -> Curve {
    Curve::Tween {
        duration: FADE_SECONDS,
        easing: Easing::EASE,
    }
}
