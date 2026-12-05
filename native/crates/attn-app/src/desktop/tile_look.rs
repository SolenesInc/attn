//! How the tiles show which one the keyboard acts on, in the tile focus style the user chose:
//! a veil dims the bodies of the agents that are not active, and while the screen shows more
//! than one tile the style marks the active one. Flush tiles carry no border, except the one a
//! desktop shows alone in focus; island tiles each carry a hairline.

use attn_ui::Tokens;
use rune::{Color, Curve, Easing, El, Shadow, el};

/// How strongly an inactive agent's body is veiled, and more lightly while zoom gives the
/// active tile most of the row.
const VEIL: f32 = 0.42;
const ZOOMED_VEIL: f32 = 0.28;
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

/// How the active tile stands out among several. Dim leaves it at that: only the others
/// fade. Rail draws a brand line down its left edge, and spotlight lifts it on a shadow with a
/// lighter header and two corner marks. Both read its title in full.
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

    /// The style the user last chose, or spotlight.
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

/// How a desktop sets its tiles. Island tiles are rounded, edged with a hairline and set apart
/// on the sidebar's ground, with no line under a header; flush tiles meet edge to edge at
/// dividers. While views are on, Home always has island tiles and every other desktop takes
/// the look the user chose.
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

    /// The look the user chose for every desktop but Home, or flush.
    pub(crate) fn chosen() -> TileLook {
        match crate::frame::pref_string(LOOK_PREF).as_deref() {
            Some("islands") => TileLook::Islands,
            _ => TileLook::Flush,
        }
    }

    pub(crate) fn choose(self) {
        crate::frame::set_pref_string(LOOK_PREF, self.name());
    }

    /// The look `desktop` takes.
    pub(super) fn on(
        desktop: &attn_client::Desktop,
        settings: &std::collections::BTreeMap<String, String>,
    ) -> TileLook {
        Self::of(
            desktop.is_home(),
            crate::setting::on(settings, "views_enabled"),
            Self::chosen(),
        )
    }

    /// The look a desktop takes: flush while views are off, else islands on Home and the
    /// chosen look elsewhere.
    pub(super) fn of(home: bool, views: bool, chosen: TileLook) -> TileLook {
        match (views, home) {
            (false, _) => TileLook::Flush,
            (true, true) => TileLook::Islands,
            (true, false) => chosen,
        }
    }
}

/// What the screen shows around the tiles.
#[derive(Clone, Copy)]
pub(super) struct Screen {
    pub islands: bool,
    /// The style that tells the active tile apart, while more than one tile is on screen. Island
    /// tiles take dim, with the active tile's hairline brighter, whatever the style.
    pub marking: Option<FocusStyle>,
    pub zoomed: bool,
    pub focus: bool,
    /// The tile fills a window of its own, where it is the one the keyboard acts on.
    pub lone: bool,
    /// Arrange mode is on: the active tile is outlined and every other tile veiled.
    pub arranging: bool,
}

impl Screen {
    /// What shows between and around the tiles.
    pub(super) fn backdrop(&self, t: &Tokens) -> Color {
        if self.islands {
            island_ground(t)
        } else {
            t.bg_tile
        }
    }

    /// Where a tile laid out at `rect` draws: inside it by half the gap between island tiles.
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

/// How one tile looks.
pub(super) struct Look {
    active: bool,
    agent: bool,
    dragged: bool,
    screen: Screen,
}

impl Look {
    pub(super) fn of(agent: bool, active: bool, dragged: bool, screen: Screen) -> Look {
        Look {
            active: active || screen.lone,
            agent,
            dragged,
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

    /// The active tile among several reads its title in full: spotlit, railed, or an island.
    fn reads_in_full(&self) -> bool {
        match self.marked() {
            Some(FocusStyle::Spotlight | FocusStyle::Rail) => true,
            Some(FocusStyle::Dim) => self.screen.islands,
            None => false,
        }
    }

    /// Veiled rather than faded: an inactive agent, or any inactive island tile.
    fn dimmed(&self) -> bool {
        (self.agent || self.screen.islands) && !self.active && !self.dragged
    }

    /// The tile's own frame: its opacity, an island tile's rounded corners, the lift of a
    /// spotlit tile, and the focus border.
    pub(super) fn frame(&self, tile: El, t: &Tokens) -> El {
        let opacity = if self.dragged {
            DRAGGED
        } else if !self.agent && !self.screen.islands && !self.active && !self.screen.arranging {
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

    /// An island tile's hairline, drawn over everything the tile holds: the sidebar well's edge,
    /// brighter on the active tile among several as on the sidebar's current row, and the focus
    /// border's ink on a tile shown alone in focus.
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

    /// The veil over a tile's body, below its header, there while an agent or an island tile is
    /// inactive, and over every tile's body but the active one's in Arrange mode.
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

    /// The dashed outline round the tile Arrange mode arranges.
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

    /// The lines the style draws over the active tile: the rail down its left edge, or the
    /// spotlight's corner marks, top left and bottom right. They come and go at once.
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

    /// An agent's name reads in full while it is active; any other tile's title, such as a
    /// document's, reads quieter, unless it is the active tile among several.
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

    /// The header's surface: an agent's lit from the top in the scheme's own text colour under a
    /// light top edge, a document's or browser's on the elevated surface, both lighter on the
    /// spotlit tile, and closed off from the body by a line.
    pub(super) fn header(&self, header: El, t: &Tokens) -> El {
        let header = if self.screen.islands {
            header
        } else {
            header.border_sides([0.0, 0.0, 1.0, 0.0], t.border)
        };
        let header = match self.header_fill(t) {
            Some(fill) => header.fill(fill),
            None if self.agent => {
                let lit = |share: f32, sheen: f32| {
                    let sheened = attn_ui::colors::mix_srgb(t.bg_tile, t.highlight, sheen);
                    attn_ui::colors::mix_srgb(sheened, t.text_primary, share)
                };
                header.gradient(lit(HEADER_LIGHT.0, HEADER_SHEEN), lit(HEADER_LIGHT.1, 0.0))
            }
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

    /// The surface under the header's hover actions, which hides the title they cover.
    pub(super) fn header_under(&self, t: &Tokens) -> Color {
        self.header_fill(t).unwrap_or_else(|| {
            if self.agent {
                attn_ui::colors::mix_srgb(t.bg_tile, t.text_primary, HEADER_FADE)
            } else {
                t.bg_elevated
            }
        })
    }

    fn header_fill(&self, t: &Tokens) -> Option<Color> {
        self.spotlit()
            .then(|| attn_ui::colors::mix_srgb(t.bg_elevated, t.text_primary, HEADER_LIFT))
    }
}

/// Island tiles round like the sidebar's well, so the two read as one family.
const ISLAND_RADIUS: attn_ui::system::Radius = attn_ui::system::Radius::Panel;

/// Island tiles stand on the panel's ground, which the sidebar and the title bar share, so the
/// tile area runs on into them without a line between.
fn island_ground(t: &Tokens) -> Color {
    t.bg_panel
}

/// The tile area of island tiles, set in by half the gap between them, so the tiles, set in by
/// half the gap again, stand as far from its edges as from each other.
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
