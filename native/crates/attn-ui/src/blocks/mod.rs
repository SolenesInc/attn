mod actions;
mod agent;
mod agent_chain;
mod agent_row;
mod arming;
mod ask_track;
mod banner;
mod bar;
mod bar_parts;
mod block;
mod bot_face;
mod bot_row;
mod byline;
mod card;
mod cells;
mod chat;
mod chat_limits;
mod chat_tree;
mod checklist;
mod choices;
mod columns;
mod crew_pill;
mod desktop_chip;
mod dialog;
mod disclosure;
mod drag_marks;
mod entry;
mod facts;
mod field;
mod figure;
mod floating_panel;
mod group;
mod header_piece;
mod id_labels;
pub mod inspector;
mod key_line;
mod lane;
mod launch_card;
mod lift;
mod link_bar;
mod list;
mod machine_status;
mod match_code;
mod measure;
mod mention;
mod menu;
mod miniature;
mod monitor;
mod monogram;
mod name_card;
mod notice;
mod page;
mod pane;
mod passage;
mod pill;
mod place;
mod player_frame;
mod popover;
mod preedit;
mod prose;
mod rail;
mod reader;
mod remark;
mod rhythm;
mod river;
mod screen;
mod section;
mod setting_group;
mod setting_row;
mod settling;
mod setup;
mod sheet;
mod shelf;
mod shelf_row;
pub mod snooze;
mod surface;
mod table;
mod tabs;
mod terminal_bar;
mod terminal_notices;
mod tile_frame;
mod tile_header;
mod tip;
mod toolbar;
mod trail;
mod tray;
mod window;

pub use actions::Actions;
pub use agent::{AgentFace, AgentLead, AgentState, SESSION_EMOJIS, agent_title};
pub use agent_chain::{ChainLine, agent_chain, agent_chain_height};
pub use agent_row::{
    AgentRow, agent_tint, asks_button, asks_marker, bot_asks_button, bot_asks_marker, chain_mark,
    priority_flag, row_control, run_mark,
};
pub use arming::{Armed, Arming};
pub use ask_track::{AskTrack, SettleButton, TrackMark, TrackNode};
pub use banner::{Banner, BannerTone};
pub use bar::Bar;
pub use bar_parts::{CriticalNotice, RunsChip, WaitingPill, owed_words};
pub use block::Block;
use bot_face::in_room;
pub use bot_face::{BotCalls, BotFace, BotSigns};
pub use bot_row::BotRow;
pub use byline::Byline;
pub use card::{Card, Standing};
pub use cells::Cells;
pub use chat::{
    ActionTone, BackgroundTask, CHAT_MEASURE, CallLine, CallMark, CallWhat, Chipped, ComposerTop,
    DiffSign, Kept, LiveCalls, LiveMark, MINIMAP_GUTTER, RowGap, USER_FOLD_HEIGHT, UserRun,
    Waiting, WaitingAs, approval_answers, approval_card, approval_kept, approval_pattern,
    call_detail, call_diff_card, call_read_card, call_shell_card, call_tool_card, card_reaction,
    chat_answer, chat_background_line, chat_background_list, chat_card_light, chat_card_row,
    chat_command_drawer, chat_command_row, chat_compaction, chat_composer_card,
    chat_composer_offer, chat_dock, chat_failed_start, chat_failure_bar, chat_failure_card,
    chat_field, chat_from_line, chat_given, chat_icon_action, chat_live_card, chat_live_line,
    chat_measure, chat_meter, chat_notice, chat_over_card, chat_pictures, chat_queue_tray,
    chat_reply_dots, chat_row, chat_rows, chat_scroll_to_end, chat_stash_drawer, chat_stash_row,
    chat_stash_shoulder, chat_stopping_action, chat_writing_area, folded_body, minimap_preview,
    minimap_tick, person_said, said_chip, spaced_row, thought_row, thought_said, within_work,
    work_line, work_rail,
};
pub use chat_limits::{
    LimitBlock, LimitColumn, chat_limit_blocks, chat_limits, limit_line_moves_at,
};
pub use chat_tree::{
    CHAT_TREE_BESIDE, CHAT_TREE_ROW, CHAT_TREE_WIDTH, ChatTreeLines, TreePlace, chat_changed_line,
    chat_line_counts, chat_place_line, chat_place_panel, chat_place_words, chat_sheet_list,
    chat_sheet_top, chat_side_sheet, chat_summary_words, chat_tree, chat_tree_row, chat_under_said,
    chat_unread, chat_version, chat_went_on,
};
pub use checklist::{Checklist, StepMark, error_box};
pub use choices::{Choices, swatches};
pub use columns::Columns;
pub use crew_pill::{ActivePill, ChiefSetup, RestingDoes, RestingPill, SetupPill};
pub use desktop_chip::{
    BADGE_OVERHANG, DesktopChip, DesktopMark, MoreDesktops, chip_strip, cut_past_badge, waiting_dot,
};
pub use dialog::{Dialog, DialogSize, TOUR_DRAWING, drawn_dialog};
pub use disclosure::Disclosure;
pub use drag_marks::{drag_ghost, drop_target};
pub use entry::{Entry, entries, entry_row, entry_rows, rail};
pub use facts::Facts;
pub use field::Field;
pub use figure::Figure;
pub use floating_panel::FloatingPanel;
pub use group::Group;
pub use header_piece::HeaderPiece;
pub use id_labels::{IdLabel, IdMark, IdPlace, id_list, id_scrim, lantern, name_in_place};
pub use inspector::Inspector;
pub use key_line::{
    HintFit, Hints, KeyFit, KeyLine, key_choice, key_choice_width, key_hint, key_tab,
};
pub use lane::{Lane, board, lanes};
pub use launch_card::LaunchCard;
pub use list::List;
pub use match_code::MatchCode;
pub use mention::{MarkIn, MentionMark};
pub use menu::Menu;
pub use miniature::{Miniature, Overview};
pub use monitor::{Monitor, MonitorLay};
pub use monogram::{AtWork, MonogramSize, PictureOn, monogram, monogram_at_work};
pub use name_card::NameCard;
pub use notice::{Notice, Refusal, Status, saved, show_refusal};
pub use page::{Head, Page};
pub use pane::Pane;
pub use passage::{
    Passage, PassageColumn, PassageLine, PassageLook, PassageMarker, PassageRoom, found_in,
};
pub use pill::pill;
pub use place::{edged, here, here_tint, place, raised_here_tint, raised_place};
pub use player_frame::PlayerFrame;
pub use popover::Popover;
pub use preedit::preedit;
pub use prose::Prose;
pub use rail::Rail;
pub use reader::{Reader, Room};
pub use remark::{Remark, Voice};
pub use rhythm::{Apart, Inline, Stack};
pub use river::{Channel, Heading, River, Spot, Stream, TIMES_HIGH, Tint, times, tints};
pub use screen::Screen;
pub use section::Section;
pub use setting_group::{SettingGroup, SettingItem};
pub use setting_row::SettingRow;
pub use settling::{Countdown, SettlingLine, settling_line};
pub use setup::{Setup, SetupTerminal};
pub use sheet::Sheet;
pub use shelf::{
    CountSide, MarkFace, MemberState, Place, Shelf, ShelfCount, ShelfEntry, ShelfMember, state_mark,
};
pub use shelf_row::{Laid, ShelfRow};

/// `blocks` one under another, spaced by what they are, for a surface that is not a page.
pub(crate) fn stacked(blocks: Vec<Block>) -> rune::El {
    block::spaced(blocks, block::inner_gap, None)
}
pub use lift::{Lift, LiftStep};
pub use link_bar::{LinkBar, bar_link};
pub use machine_status::machine_status;
pub use surface::Surface;
pub use tabs::{Tab, Tabs, name_field};
pub use terminal_bar::TerminalBar;
pub use terminal_notices::terminal_notices;
pub use tile_frame::{island_area, island_terminal, tile_area, tile_content};
pub use tile_header::{HeaderEnd, Settling, SettlingChip, TileHeader, Verdict, VerdictChip};
pub use tip::tip;
pub use toolbar::Toolbar;
pub use trail::Trail;
pub use tray::Tray;
pub use window::{Foot, WindowBar, at_foot, pointing_ring};

pub use measure::{DOCUMENT, DOCUMENT_EDGE, DOCUMENT_GUTTER, document_inset, document_inside};
pub use table::{Column, Empty, SubRow, Table, TableColumns, TableRow};
