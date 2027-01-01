//! attn's outlined icons, drawn by `rune::icon` in their element's colour. Each body is an SVG with
//! its stroke.

use rune::Icon;

macro_rules! outline {
    ($name:ident, $view:expr, $width:expr, $body:expr) => {
        pub static $name: Icon = Icon {
            name: concat!("attn-", stringify!($name)),
            view: $view,
            body: concat!(
                r#"<g fill="none" stroke="currentColor" stroke-width=""#,
                $width,
                r#"" stroke-linecap="round" stroke-linejoin="round">"#,
                $body,
                "</g>"
            ),
        };
    };
}

outline!(CHEVRON_DOWN, 10.0, "1.5", r#"<path d="M2 3.5l3 3 3-3"/>"#);
outline!(BACK, 16.0, "1.5", r#"<path d="M9.8 3.4 5.2 8l4.6 4.6"/>"#);
outline!(
    FORWARD,
    16.0,
    "1.5",
    r#"<path d="M6.2 3.4 10.8 8l-4.6 4.6"/>"#
);
outline!(
    MESSAGE,
    24.0,
    "1.8",
    r#"<path d="M4 5h16v11H10l-4 4v-4H4z"/>"#
);
outline!(
    CHAT_TREE,
    24.0,
    "1.8",
    r#"<circle cx="6" cy="5" r="2"/><circle cx="6" cy="19" r="2"/><circle cx="18" cy="12" r="2"/><path d="M6 7v10M6 7c0 5 5 5 10 5"/>"#
);
outline!(
    CHEVRON_UP_DOWN,
    16.0,
    "1.25",
    r#"<path d="M5.5 6.25L8 3.75L10.5 6.25M5.5 9.75L8 12.25L10.5 9.75"/>"#
);
outline!(
    RESIZE_GRIP,
    10.0,
    "1",
    r#"<path d="M9 3L3 9M9 6.5L6.5 9"/>"#
);
outline!(
    EYE,
    16.0,
    "1.4",
    r#"<path d="M1.6 8S4 3.6 8 3.6 14.4 8 14.4 8 12 12.4 8 12.4 1.6 8 1.6 8Z"/><circle cx="8" cy="8" r="1.9"/>"#
);
outline!(CHECK, 16.0, "1.6", r#"<path d="m3.2 8.4 3 3 6.6-6.8"/>"#);
outline!(
    COMPACTION,
    16.0,
    "1.4",
    r#"<path d="M2.7 9.3h4v4"/><path d="M13.3 6.7h-4v-4"/><path d="M9.3 6.7 14 2"/><path d="M2 14l4.7-4.7"/>"#
);
outline!(
    GARDEN,
    16.0,
    "1.4",
    r#"<path d="M8 14V7.4"/><path d="M8 7.4C8 5.3 6.4 3.6 4.2 3.6c0 2.1 1.6 3.8 3.8 3.8Z"/><path d="M8 7.4c0-2.1 1.6-3.8 3.8-3.8 0 2.1-1.6 3.8-3.8 3.8Z"/>"#
);
outline!(
    LEDGER,
    16.0,
    "1.4",
    r#"<rect x="1.8" y="3" width="12.4" height="10" rx="1.6"/><path d="m4.8 6.9 1.9 1.9-1.9 1.9"/><path d="M8.8 10.7h2.6"/>"#
);
outline!(
    AUTOMATIONS,
    16.0,
    "1.4",
    r#"<path d="M8 1.6 9.6 5l3.6.6-2.6 2.6.6 3.6-3.2-1.7-3.2 1.7.6-3.6L2.8 5.6 6.4 5 8 1.6Z"/><circle cx="8" cy="8" r="1.3" fill="currentColor" stroke="none"/>"#
);
outline!(
    COMMANDS,
    16.0,
    "1.4",
    r#"<path d="M9.5 1.5 3 9h4l-.5 5.5L13 7H9z"/>"#
);
outline!(
    QUEUE_FLOW,
    16.0,
    "1.4",
    r#"<path d="M6 3h8M6 8h8M6 13h8"/><path d="m1.5 6 2 2-2 2"/><path d="M2.5 3h.01M2.5 13h.01"/>"#
);
outline!(
    DESKTOP_FLOW,
    16.0,
    "1.4",
    r#"<rect x="2" y="2" width="12" height="9" rx="1.5"/><path d="M8 11v3M5.5 14h5"/>"#
);
outline!(
    MACHINES,
    16.0,
    "1.4",
    r#"<rect x="2" y="2.5" width="12" height="4.5" rx="1.2"/><rect x="2" y="9" width="12" height="4.5" rx="1.2"/><path d="M4.6 4.75h.01M4.6 11.25h.01"/>"#
);
outline!(
    ARTIFACT,
    16.0,
    "1.4",
    r#"<rect x="2" y="2.5" width="12" height="11" rx="1.5"/><path d="M8 5.4l.8 1.8 1.8.8-1.8.8L8 10.6l-.8-1.8L5.4 8l1.8-.8Z"/>"#
);
outline!(COLLAPSE, 16.0, "1.4", r#"<path d="M10 3 5 8l5 5"/>"#);
outline!(EXPAND, 16.0, "1.4", r#"<path d="M6 3l5 5-5 5"/>"#);
outline!(
    BELL,
    16.0,
    "1.4",
    r#"<path d="M8 2.2c-2.1 0-3.5 1.6-3.5 3.7 0 2.6-.7 3.6-1.4 4.3-.3.3-.1.9.4.9h9c.5 0 .7-.6.4-.9-.7-.7-1.4-1.7-1.4-4.3 0-2.1-1.4-3.7-3.5-3.7Z"/><path d="M6.6 12.6a1.5 1.5 0 0 0 2.8 0"/>"#
);
outline!(
    ASKS,
    16.0,
    "1.4",
    r#"<path d="M2.5 4A1.5 1.5 0 0 1 4 2.5h8A1.5 1.5 0 0 1 13.5 4v6a1.5 1.5 0 0 1-1.5 1.5H7l-3 2.5v-2.5A1.5 1.5 0 0 1 2.5 10Z"/><path d="M6.6 5.6a1.5 1.5 0 1 1 2 1.4c-.4.2-.6.5-.6.9v.2M8 9.4v.01"/>"#
);
outline!(
    HOME,
    16.0,
    "1.4",
    r#"<path d="M2.5 7.2 8 2.8l5.5 4.4v5.8a.5.5 0 0 1-.5.5H9.5V9H6.5v4.5H3a.5.5 0 0 1-.5-.5Z"/>"#
);
outline!(
    SETTINGS,
    24.0,
    "2",
    r#"<circle cx="12" cy="12" r="3"/><path d="M19.4 15a1.65 1.65 0 0 0 .33 1.82l.06.06a2 2 0 0 1 0 2.83 2 2 0 0 1-2.83 0l-.06-.06a1.65 1.65 0 0 0-1.82-.33 1.65 1.65 0 0 0-1 1.51V21a2 2 0 0 1-2 2 2 2 0 0 1-2-2v-.09A1.65 1.65 0 0 0 9 19.4a1.65 1.65 0 0 0-1.82.33l-.06.06a2 2 0 0 1-2.83 0 2 2 0 0 1 0-2.83l.06-.06a1.65 1.65 0 0 0 .33-1.82 1.65 1.65 0 0 0-1.51-1H3a2 2 0 0 1-2-2 2 2 0 0 1 2-2h.09A1.65 1.65 0 0 0 4.6 9a1.65 1.65 0 0 0-.33-1.82l-.06-.06a2 2 0 0 1 0-2.83 2 2 0 0 1 2.83 0l.06.06a1.65 1.65 0 0 0 1.82.33H9a1.65 1.65 0 0 0 1-1.51V3a2 2 0 0 1 2-2 2 2 0 0 1 2 2v.09a1.65 1.65 0 0 0 1 1.51 1.65 1.65 0 0 0 1.82-.33l.06-.06a2 2 0 0 1 2.83 0 2 2 0 0 1 0 2.83l-.06.06a1.65 1.65 0 0 0-.33 1.82V9a1.65 1.65 0 0 0 1.51 1H21a2 2 0 0 1 2 2 2 2 0 0 1-2 2h-.09a1.65 1.65 0 0 0-1.51 1z"/>"#
);
outline!(
    REFRESH,
    24.0,
    "2.5",
    r#"<path d="M21 12a9 9 0 1 1-9-9c2.52 0 4.93 1 6.74 2.74L21 8"/><path d="M21 3v5h-5"/>"#
);
outline!(
    REFRESH_FAILED,
    24.0,
    "2.5",
    r#"<circle cx="12" cy="12" r="10"/><path d="M12 8v4"/><path d="M12 16h.01"/>"#
);
outline!(
    RATE_LIMITED,
    24.0,
    "2",
    r#"<circle cx="12" cy="12" r="10"/><path d="M12 6v6l4 2"/>"#
);
outline!(
    PENCIL,
    16.0,
    "1.3",
    r#"<path d="m10.5 2.5 3 3-7.5 7.5-4 1 1-4zM9 4l3 3"/>"#
);
outline!(
    TRASH,
    16.0,
    "1.3",
    r#"<path d="M2 4h12M6 4V2h4v2M4 4l.5 10h7L12 4M6.5 7v4M9.5 7v4"/>"#
);
outline!(
    CONTEXT,
    24.0,
    "1.6",
    r#"<path d="M6 3.5h9l3 3V20a1 1 0 0 1-1 1H6a1 1 0 0 1-1-1V4.5a1 1 0 0 1 1-1Z"/><path d="M15 3.5V7h3M8 11h7M8 14.5h7M8 18h4"/>"#
);
outline!(
    ATTENTION,
    24.0,
    "1.6",
    r#"<path d="M12 3.5a6 6 0 0 0-6 6v3.2L4.5 16h15L18 12.7V9.5a6 6 0 0 0-6-6Z"/><path d="M9.5 19a2.8 2.8 0 0 0 5 0"/>"#
);
outline!(
    KEYBOARD,
    24.0,
    "1.6",
    r#"<rect x="3" y="6" width="18" height="12" rx="2"/><path d="M7 10h.01M11 10h.01M15 10h.01M8 13.5h8"/>"#
);
outline!(
    BOARD,
    16.0,
    "1.4",
    r#"<rect x="2.5" y="2.5" width="3" height="11" rx="0.8"/><rect x="6.5" y="2.5" width="3" height="7" rx="0.8"/><rect x="10.5" y="2.5" width="3" height="9" rx="0.8"/>"#
);
outline!(
    NOTEBOOK,
    16.0,
    "1.4",
    r#"<path d="M4 2.5h7.5a1 1 0 0 1 1 1v9a1 1 0 0 1-1 1H4Z"/><path d="M4 2.5a1.5 1.5 0 0 0-1.5 1.5v8A1.5 1.5 0 0 0 4 13.5"/><path d="M6 5.5h4M6 8h4" stroke-width="1.3"/>"#
);
outline!(
    AGENT,
    24.0,
    "1.9",
    r#"<rect x="3" y="4" width="18" height="16" rx="3"/><path d="M8 10v2m8-2v2m-7 4h6"/>"#
);
outline!(
    TERMINAL,
    16.0,
    "1.5",
    r#"<path d="m2.5 4 4.5 4-4.5 4M9 12.5h4.5"/>"#
);
outline!(
    BACKGROUND,
    16.0,
    "1.4",
    r#"<path d="M8 2.5 14 5.5 8 8.5 2 5.5Z"/><path d="M2.5 8.5 8 11.2l5.5-2.7"/><path d="M2.5 11.3 8 14l5.5-2.7"/>"#
);
outline!(
    MARKDOWN,
    16.0,
    "1.3",
    r#"<rect x="1.5" y="3" width="13" height="10" rx="1.5"/><path d="M3.6 10.4V5.6l2 2.4 2-2.4v4.8"/><path d="M10.6 5.6v4.2M9 8.4l1.6 1.6 1.6-1.6"/>"#
);
outline!(
    BROWSER,
    16.0,
    "1.3",
    r#"<circle cx="8" cy="8" r="6"/><path d="M2 8h12M8 2c-2 2-2 10 0 12M8 2c2 2 2 10 0 12"/>"#
);
outline!(
    DEVTOOLS,
    16.0,
    "1.4",
    r#"<path d="M5.2 4.6 1.8 8l3.4 3.4M10.8 4.6 14.2 8l-3.4 3.4M9.3 3.2l-2.6 9.6"/>"#
);
outline!(
    EXTENSIONS,
    16.0,
    "1.4",
    r#"<path d="M3 5.5h3.2a1.7 1.7 0 1 1 3.1 0h3.2v3.2a1.7 1.7 0 1 1 0 3.1v2.2H3z"/>"#
);
outline!(
    EDITOR,
    16.0,
    "1.4",
    r#"<path d="M3 2.5h7.5v2"/><path d="M8.5 3h4.5v4.5"/><path d="m7 9 6-6"/><path d="M13 9.5v3a1 1 0 0 1-1 1H3.5a1 1 0 0 1-1-1V4a1 1 0 0 1 1-1h3"/>"#
);
outline!(
    RECENT,
    16.0,
    "1.6",
    r#"<circle cx="8" cy="8" r="6"/><path d="M8 4.8V8l2.2 1.4"/>"#
);
outline!(
    OPENED,
    16.0,
    "1.6",
    r#"<path d="M5 11 11 5"/><path d="M6 5h5v5"/>"#
);
outline!(
    FOLDER,
    16.0,
    "1.6",
    r#"<path d="M2 4.5h4l1.4 1.6H14v6.4H2z"/>"#
);
outline!(
    REPO,
    16.0,
    "1.6",
    r#"<circle cx="4.5" cy="4" r="1.6"/><circle cx="4.5" cy="12" r="1.6"/><circle cx="11.5" cy="6" r="1.6"/><path d="M4.5 5.6v4.8M11.5 7.6c0 2-2.5 2.2-7 3"/>"#
);
outline!(PLUS, 16.0, "1.6", r#"<path d="M8 3v10M3 8h10"/>"#);
outline!(
    REPOSITORY,
    16.0,
    "1.4",
    r#"<path d="M3.5 2.5h8.5v10H5a1.5 1.5 0 0 0-1.5 1.5z"/><path d="M3.5 14V3.5"/><path d="M6 5.5h3.5"/>"#
);
outline!(
    CLONE,
    16.0,
    "1.4",
    r#"<circle cx="5" cy="4" r="1.5"/><circle cx="5" cy="12" r="1.5"/><circle cx="11" cy="6" r="1.5"/><path d="M5 5.5v5M11 7.5c0 2-2 2.5-6 3"/>"#
);
outline!(
    ROUTE,
    16.0,
    "1.4",
    r#"<circle cx="3.5" cy="8" r="1.6"/><path d="M5 8h3M8 8c2 0 2-4 4.5-4M8 8c2 0 2 4 4.5 4"/><path d="m11 2.6 1.6 1.4L11 5.4M11 10.6l1.6 1.4-1.6 1.4"/>"#
);
outline!(
    PIN,
    16.0,
    "1.4",
    r#"<path d="M9.6 2.4l4 4-1.7.7-2.4 2.4.2 2.5-1 1-5.7-5.7 1-1 2.5.2 2.4-2.4z"/><path d="M5.2 10.8 2.4 13.6"/>"#
);
outline!(
    STAR,
    16.0,
    "1.4",
    r#"<path d="m8 2 1.8 3.8 4.2.6-3 2.9.7 4.1L8 11.4l-3.7 2 .7-4.1-3-2.9 4.2-.6Z"/>"#
);
outline!(
    STAR_SOLID,
    16.0,
    "1.4",
    r#"<path d="m8 2 1.8 3.8 4.2.6-3 2.9.7 4.1L8 11.4l-3.7 2 .7-4.1-3-2.9 4.2-.6Z" fill="currentColor"/>"#
);
outline!(
    MAIN_BRANCH,
    16.0,
    "1.6",
    r#"<circle cx="8" cy="8" r="2.6"/><path d="M8 2v3.4M8 10.6V14"/>"#
);
outline!(
    BRANCH,
    16.0,
    "1.6",
    r#"<circle cx="4.5" cy="4" r="1.6"/><circle cx="11.5" cy="12" r="1.6"/><path d="M4.5 5.6c0 4 7 2.4 7 4.8"/>"#
);
outline!(
    STOP,
    16.0,
    "1.5",
    r#"<rect x="3.5" y="3.5" width="9" height="9" rx="2"/>"#
);
outline!(
    STOP_SOLID,
    16.0,
    "1.5",
    r#"<rect x="4.2" y="4.2" width="7.6" height="7.6" rx="1.5" fill="currentColor" stroke="none"/>"#
);
outline!(
    ARROW_UP,
    16.0,
    "1.8",
    r#"<path d="M8 12.6V3.4"/><path d="M4.2 7.2 8 3.4l3.8 3.8"/>"#
);
outline!(
    ARROW_DOWN,
    16.0,
    "1.8",
    r#"<path d="M8 3.4v9.2"/><path d="M4.2 8.8 8 12.6l3.8-3.8"/>"#
);
outline!(
    TEXT,
    16.0,
    "1.4",
    r#"<path d="M3.4 4.9V3.3h9.2v1.6M8 3.3v9.4M6.2 12.7h3.6"/>"#
);
outline!(
    HEADING_1,
    16.0,
    "1.4",
    r#"<path d="M1.8 3.8v8.4M7.4 3.8v8.4M1.8 8h5.6"/><path d="m10.6 8.6 2-1.3v4.9"/>"#
);
outline!(
    HEADING_2,
    16.0,
    "1.4",
    r#"<path d="M1.8 3.8v8.4M7.4 3.8v8.4M1.8 8h5.6"/><path d="M10.4 8.7c.2-.9.9-1.4 1.8-1.4 1 0 1.8.6 1.8 1.5 0 1.3-2.5 1.9-3.6 3.4H14"/>"#
);
outline!(
    HEADING_3,
    16.0,
    "1.4",
    r#"<path d="M1.8 3.8v8.4M7.4 3.8v8.4M1.8 8h5.6"/><path d="M10.6 7.3h3.1l-1.8 1.9c1.2 0 2.1.6 2.1 1.5s-.8 1.5-1.8 1.5c-.8 0-1.5-.3-1.8-.9"/>"#
);
outline!(
    CHECKLIST,
    16.0,
    "1.4",
    r#"<rect x="2.5" y="2.5" width="11" height="11" rx="2"/><path d="m5.4 8.2 1.8 1.8 3.4-3.8"/>"#
);
outline!(
    BULLETED_LIST,
    16.0,
    "1.4",
    r#"<circle cx="3" cy="4.6" r="1" fill="currentColor" stroke="none"/><circle cx="3" cy="11.4" r="1" fill="currentColor" stroke="none"/><path d="M6.6 4.6h7M6.6 11.4h7"/>"#
);
outline!(
    NUMBERED_LIST,
    16.0,
    "1.3",
    r#"<path d="m2.2 3.2 1.2-.7v3.7"/><path d="M2 10.4c.1-.6.6-1 1.2-1s1.2.4 1.2 1c0 .9-1.7 1.4-2.4 2.6h2.4"/><path d="M7 4.6h6.6M7 11.4h6.6"/>"#
);
outline!(
    QUOTE,
    16.0,
    "1.4",
    r#"<path d="M2.8 3.2v9.6M6 4.6h7.4M6 8h7.4M6 11.4h4.6"/>"#
);
outline!(
    TOGGLE,
    16.0,
    "1.4",
    r#"<path d="M2.4 3 5 4.7 2.4 6.4Z" fill="currentColor"/><path d="M8 4.7h5.6M8 11.4h5.6"/>"#
);
outline!(
    TABLE,
    16.0,
    "1.4",
    r#"<rect x="2" y="3" width="12" height="10" rx="1.5"/><path d="M2 6.4h12M2 9.7h12M7 6.4V13"/>"#
);
outline!(
    COLUMNS,
    16.0,
    "1.4",
    r#"<rect x="2" y="3" width="12" height="10" rx="1.5"/><path d="M8 3v10"/>"#
);
outline!(
    CODE,
    16.0,
    "1.4",
    r#"<path d="M5.4 4.4 1.8 8l3.6 3.6M10.6 4.4 14.2 8l-3.6 3.6"/>"#
);
outline!(
    DIAGRAM,
    16.0,
    "1.4",
    r#"<rect x="2" y="2.5" width="5.4" height="4" rx="1"/><rect x="8.6" y="9.5" width="5.4" height="4" rx="1"/><path d="M4.7 6.5v5h3.9"/>"#
);
outline!(
    IMAGE,
    16.0,
    "1.4",
    r#"<rect x="2" y="3" width="12" height="10" rx="1.5"/><circle cx="5.4" cy="6.2" r="1"/><path d="m2.4 11.6 3.2-2.8 2.2 1.8 2.8-3 3.2 3.2"/>"#
);
outline!(DIVIDER, 16.0, "1.4", r#"<path d="M2 8h12"/>"#);
outline!(
    PLAY,
    16.0,
    "1.5",
    r#"<path d="M5.2 3.2 12.8 8 5.2 12.8Z" fill="currentColor" stroke="none"/>"#
);
outline!(
    PAUSE,
    16.0,
    "1.5",
    r#"<g fill="currentColor" stroke="none"><rect x="4" y="3.2" width="2.8" height="9.6" rx=".6"/><rect x="9.2" y="3.2" width="2.8" height="9.6" rx=".6"/></g>"#
);
outline!(
    FULL_SCREEN,
    16.0,
    "1.5",
    r#"<path d="M9.6 2.8h3.6v3.6M13.2 2.8 9.2 6.8M6.4 13.2H2.8V9.6M2.8 13.2l4-4"/>"#
);
outline!(
    LEAVE_FULL_SCREEN,
    16.0,
    "1.5",
    r#"<path d="M12.8 6.8H9.2V3.2M9.2 6.8l4-4M3.2 9.2h3.6v3.6M6.8 9.2l-4 4"/>"#
);
outline!(
    VIDEO,
    16.0,
    "1.4",
    r#"<rect x="1.8" y="3" width="12.4" height="10" rx="1.6"/><path d="M6.6 5.9 10 8l-3.4 2.1Z" fill="currentColor"/>"#
);
outline!(
    QUEUE_ADD,
    16.0,
    "1.5",
    r#"<path d="M2.5 4.2h8.5M2.5 8h6M2.5 11.8h6M12.2 8.2v5M9.7 10.7h5"/>"#
);
outline!(
    STEER,
    16.0,
    "1.5",
    r#"<path d="M9.8 2.6l3.6 3.6-3.6 3.6"/><path d="M2.8 13.4V9.2a3 3 0 0 1 3-3h7.4"/>"#
);
outline!(
    BRAIN,
    16.0,
    "1.35",
    r#"<path d="M8 3.4a2.4 2.4 0 0 0-4.4 1.3 2.4 2.4 0 0 0-.4 4.3 2.4 2.4 0 0 0 2.4 3.4h.4A2 2 0 0 0 8 10.5Z"/><path d="M8 3.4a2.4 2.4 0 0 1 4.4 1.3 2.4 2.4 0 0 1 .4 4.3 2.4 2.4 0 0 1-2.4 3.4H10A2 2 0 0 1 8 10.5Z"/>"#
);
outline!(
    PLUG,
    16.0,
    "1.4",
    r#"<path d="M6 2.2v3.3M10 2.2v3.3M4.4 5.5h7.2v2.3a3.6 3.6 0 0 1-7.2 0Z"/><path d="M8 11.4V14"/>"#
);
outline!(
    SKILL,
    16.0,
    "1.4",
    r#"<path d="M7.2 2.6 8.6 6.8 12.8 8.2 8.6 9.6 7.2 13.8 5.8 9.6 1.6 8.2 5.8 6.8Z"/><path d="M12.8 2v3M11.3 3.5h3"/>"#
);
outline!(
    SLASH,
    16.0,
    "1.4",
    r#"<rect x="2.2" y="2.2" width="11.6" height="11.6" rx="2.4"/><path d="M9.6 5.2 6.4 10.8"/>"#
);
outline!(
    COPY,
    16.0,
    "1.4",
    r#"<rect x="5.5" y="5.5" width="8" height="8" rx="1.5"/><path d="M10.5 3.5v-.5a1 1 0 0 0-1-1H3.5a1 1 0 0 0-1 1v6a1 1 0 0 0 1 1h.5"/>"#
);
outline!(
    DOWNLOAD,
    16.0,
    "1.4",
    r#"<path d="M8 2.7v7.4"/><path d="m5 7.1 3 3 3-3"/><path d="M3 13.2h10"/>"#
);
outline!(
    MACHINE,
    16.0,
    "1.6",
    r#"<rect x="2" y="3" width="12" height="8" rx="1.2"/><path d="M6 13.5h4M8 11v2.5"/>"#
);
outline!(
    ELSEWHERE,
    16.0,
    "1.6",
    r#"<circle cx="7" cy="7" r="4"/><path d="M10 10l3.5 3.5"/>"#
);
outline!(
    DELETE,
    16.0,
    "1.6",
    r#"<path d="M3 5h10M6 5V3.5h4V5M5 5l.6 8h4.8L11 5"/>"#
);
outline!(
    FRAME_OUT,
    12.0,
    "1.25",
    r#"<path d="M4.5 1.5H1.5V4.5M7.5 10.5H10.5V7.5"/>"#
);
outline!(
    FRAME_IN,
    12.0,
    "1.25",
    r#"<path d="M1.5 4.5H4.5V1.5M10.5 7.5H7.5V10.5"/>"#
);
outline!(
    FOCUS_AGENT,
    16.0,
    "1.4",
    r#"<path d="M6 2.5H2.5V6M10 2.5h3.5V6M6 13.5H2.5V10M10 13.5h3.5V10"/>"#
);
outline!(
    FOCUS_DOCUMENT,
    16.0,
    "1.5",
    r#"<path d="M2.75 6V2.75H6M10 2.75h3.25V6M13.25 10v3.25H10M6 13.25H2.75V10"/>"#
);
outline!(
    UNFOCUS,
    16.0,
    "1.4",
    r#"<path d="M2.5 6H6V2.5M13.5 6H10V2.5M2.5 10H6v3.5M13.5 10H10v3.5"/>"#
);
outline!(
    POP_OUT,
    16.0,
    "1.3",
    r#"<path d="M9.5 2.5h4v4M13.5 2.5L8 8M6.5 3.5h-4v10h10v-4"/>"#
);
outline!(
    BRING_BACK,
    16.0,
    "1.3",
    r#"<path d="M6.5 13.5h-4v-4M2.5 13.5L8 8M9.5 2.5h4v10h-10"/>"#
);
outline!(
    REVIEW_NOTES,
    16.0,
    "1.5",
    r#"<path d="M3.25 3.25h9.5v7H7l-3.75 2.5v-9.5Z"/>"#
);
outline!(
    ANNOTATION_DELETE,
    24.0,
    "2",
    r#"<path d="M19 7l-.867 12.142A2 2 0 0116.138 21H7.862a2 2 0 01-1.995-1.858L5 7m5 4v6m4-6v6m1-10V4a1 1 0 00-1-1h-4a1 1 0 00-1 1v3M4 7h16"/>"#
);
outline!(
    ANNOTATION_COMMENT,
    24.0,
    "2",
    r#"<path d="M7 8h10M7 12h4m1 8l-4-4H5a2 2 0 01-2-2V6a2 2 0 012-2h14a2 2 0 012 2v8a2 2 0 01-2 2h-3l-4 4z"/>"#
);
outline!(
    ANNOTATION_CANCEL,
    24.0,
    "2",
    r#"<path d="M6 18L18 6M6 6l12 12"/>"#
);
outline!(
    ANNOTATION_LABEL,
    24.0,
    "2",
    r#"<path d="M13 10V3L4 14h7v7l9-11h-7z"/>"#
);
outline!(
    CREW_SUN,
    20.0,
    "1.3",
    r#"<path d="M10 13H8.04M10 13h1.96" opacity="0.45"/><path d="M5.24 11.45 4.13 11.09M7.06 8.95 6.37 8.01M10 8V6.83M12.94 8.95l.69-.94M14.76 11.45l1.11-.36"/><circle cx="10" cy="13" r="3.4" fill="currentColor" stroke="none"/>"#
);

outline!(
    NEEDS_YOU,
    16.0,
    "1.6",
    r#"<path d="M8 2.2 14.3 13H1.7z"/><path d="M8 6.6v3.2M8 11.5v.1"/>"#
);
outline!(
    FAILED,
    16.0,
    "1.6",
    r#"<circle cx="8" cy="8" r="6"/><path d="M5.8 5.8l4.4 4.4M10.2 5.8l-4.4 4.4"/>"#
);
outline!(
    DONE,
    16.0,
    "1.6",
    r#"<circle cx="8" cy="8" r="6"/><path d="M5.3 8.2l1.9 1.9 3.6-4"/>"#
);
outline!(WORKING, 16.0, "1.6", r#"<path d="M8 2a6 6 0 1 0 6 6"/>"#);
outline!(
    FILE,
    16.0,
    "1.4",
    r#"<path d="M4 1.8h5.2L12.4 5v9.2H4z"/><path d="M9 1.8V5h3.4"/><path d="M6 8.4h4.4M6 11h4.4"/>"#
);
outline!(
    PLAN,
    16.0,
    "1.4",
    r#"<path d="m2.2 4.2 1.2 1.2 2-2.2M2.2 9.8l1.2 1.2 2-2.2"/><path d="M7.6 4.4h6.2M7.6 10h6.2"/>"#
);
outline!(
    ALERT_NOTE,
    16.0,
    "1.4",
    r#"<circle cx="8" cy="8" r="6"/><path d="M8 7.5v3.5M8 5.2v.1"/>"#
);
outline!(
    ALERT_TIP,
    16.0,
    "1.4",
    r#"<path d="M6 11.2c0-1.1-.8-1.8-1.4-2.6a4 4 0 1 1 6.8 0c-.6.8-1.4 1.5-1.4 2.6"/><path d="M6.2 13h3.6M6.8 14.5h2.4"/>"#
);
outline!(
    ALERT_IMPORTANT,
    16.0,
    "1.4",
    r#"<path d="M2.5 3.8A1.3 1.3 0 0 1 3.8 2.5h8.4a1.3 1.3 0 0 1 1.3 1.3v6.4a1.3 1.3 0 0 1-1.3 1.3H6.6L3.8 14v-2.5a1.3 1.3 0 0 1-1.3-1.3Z"/><path d="M8 5.2v2.8M8 9.8v.1"/>"#
);
outline!(
    ALERT_WARNING,
    16.0,
    "1.4",
    r#"<path d="M8 2.2 14.3 13H1.7z"/><path d="M8 6.4v3.2M8 11.3v.1"/>"#
);
outline!(
    ALERT_CAUTION,
    16.0,
    "1.4",
    r#"<path d="M5.5 2h5L14 5.5v5L10.5 14h-5L2 10.5v-5Z"/><path d="M8 5.2v3.3M8 10.7v.1"/>"#
);

/// Characters attn shows that no bundled font carries, drawn as that character looks.
macro_rules! mark {
    ($name:ident, $body:expr) => {
        pub static $name: Icon = Icon {
            name: concat!("attn-mark-", stringify!($name)),
            view: 16.0,
            body: $body,
        };
    };
}

mark!(
    DISCLOSE_OPEN,
    r#"<path fill="currentColor" d="M5 6.5h6L8 10z"/>"#
);
mark!(
    DISCLOSE_CLOSED,
    r#"<path fill="currentColor" d="M6.5 5v6L10 8z"/>"#
);
mark!(
    SEARCH,
    r#"<g fill="none" stroke="currentColor" stroke-width="1.3" stroke-linecap="round"><circle cx="9.5" cy="6.5" r="3.5"/><path d="M7 9 3 13"/></g>"#
);
mark!(
    CHIEF,
    r#"<path fill="none" stroke="currentColor" stroke-width="1.2" stroke-linejoin="round" d="M2 10.5 7 6v4.5L14 5.5"/>"#
);
mark!(
    MOON,
    r#"<path fill="none" stroke="currentColor" stroke-width="1.2" stroke-linejoin="round" d="M8 2.5a4 4 0 0 0 5.5 5.5 5.5 5.5 0 1 1-5.5-5.5Z"/>"#
);
mark!(
    FLAG,
    r#"<path fill="none" stroke="currentColor" stroke-width="1.2" stroke-linecap="round" d="M4 2.5v11"/><path fill="currentColor" d="M4.6 2.8h8l-2 2.6 2 2.6h-8Z"/>"#
);
mark!(
    OVERVIEW,
    r#"<g fill="none" stroke="currentColor" stroke-width="1"><rect x="3.5" y="3.5" width="9" height="9"/><path d="M8 3.5v9M3.5 8h9"/></g>"#
);
mark!(
    GRIP,
    r#"<g fill="currentColor"><circle cx="6" cy="4" r="1.2"/><circle cx="10" cy="4" r="1.2"/><circle cx="6" cy="8" r="1.2"/><circle cx="10" cy="8" r="1.2"/><circle cx="6" cy="12" r="1.2"/><circle cx="10" cy="12" r="1.2"/></g>"#
);

macro_rules! seed {
    ($name:ident, $body:expr) => {
        static $name: Icon = Icon {
            name: concat!("attn-seed-", stringify!($name)),
            view: 32.0,
            body: concat!(
                r#"<g fill="none" stroke="currentColor" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round">"#,
                $body,
                "</g>"
            ),
        };
    };
}

seed!(
    SEED_PLANTED,
    r#"<path opacity="0.42" d="M5 25.5c3-1.1 5-1.1 7 0m8 0c2-1.1 4-1.1 7 0"/><path fill="currentColor" fill-opacity="0.15" d="M20.7 9.6c2.6 3.8.7 10-4.2 12.1-3.8 1.7-6.9-.4-6-4.5 1-4.6 6.4-8.5 10.2-7.6Z"/><path stroke-width="1.1" opacity="0.62" d="M18 12.6c-2.6 1.3-4.3 3.7-4.6 6.3"/><g opacity="0.42"><path d="M9 28h2m10 0h2"/><circle cx="16" cy="27.5" r=".65" fill="currentColor" stroke="none"/></g>"#
);
seed!(
    SEED_GROWING,
    r#"<path opacity="0.42" d="M7 28h18"/><path d="M16 27V14"/><path fill="currentColor" fill-opacity="0.15" d="M15.9 20C9.6 20.3 6.1 17 6.5 11.7c5.5-.6 9.4 2.5 9.4 8.3Z"/><path stroke-width="1.1" opacity="0.62" d="m10 15 5.8 5"/><path fill="currentColor" fill-opacity="0.15" d="M16 16c.4-6.6 4.2-10 10-9.6.5 5.7-3.4 9.8-10 9.6Z"/><path stroke-width="1.1" opacity="0.62" d="m16.3 15.7 6-5.8"/>"#
);
seed!(
    SEED_PARKED,
    r#"<path opacity="0.42" d="M7 28h18"/><path d="M16 27v-3"/><path fill="currentColor" fill-opacity="0.15" d="M16 11.5c-5.6.5-8.6 5.1-6.8 9.1 1.9 4.1 11.2 4.5 13.3.4 2.1-4-1-8.8-6.5-9.5Z"/><path stroke-width="1.1" opacity="0.62" d="M16 11.7c-.7 2.4.3 4 2.7 4.7"/><path d="M11.5 18.8q1.7 1.6 3.4 0m3 .2q1.3 1.2 2.6-.2"/><path fill="currentColor" fill-opacity="0.15" d="M24.8 3.8c-1 3.8.9 5.6 4 5-1.2 3.7-6 4-7.5.9-1.2-2.6.5-5.2 3.5-5.9Z"/>"#
);
seed!(
    SEED_HARVESTED,
    r#"<path stroke-width="1.1" opacity="0.62" d="M10 15v-3a6 6 0 0 1 12 0v3"/><circle fill="currentColor" fill-opacity="0.15" cx="10.7" cy="14" r="3.4"/><path stroke-width="1.1" opacity="0.62" d="m11 10.5-.8-1.8"/><circle fill="currentColor" fill-opacity="0.15" cx="16.4" cy="11.9" r="3.4"/><path fill="currentColor" fill-opacity="0.15" stroke-width="1.1" opacity="0.62" d="M16.3 8.4c.4-2.4 2-3.1 3.5-2.5-.3 2-1.6 2.8-3.5 2.5Z"/><circle fill="currentColor" fill-opacity="0.15" cx="22" cy="14" r="3.3"/><path fill="currentColor" fill-opacity="0.15" d="M6.3 17.1h19.4l-2.4 10H8.7l-2.4-10Z"/><path d="M5.5 16.9h21"/><path stroke-width="1.1" opacity="0.62" d="m11.3 19.9.8 4.5m3.9-4.5v4.5m4.7-4.5-.8 4.5M9.5 22.1h13"/>"#
);
seed!(
    SEED_WITHERED,
    r#"<path opacity="0.42" d="M6 28.5h12"/><path d="M14 27.5c.8-4.7 2.1-8.5 2.1-13.1 0-4.8 5.9-7.4 8.5-3.7"/><path fill="currentColor" fill-opacity="0.15" d="M15.4 21c-5 .2-8.2-2.8-8.1-6.9 4.9.3 7.6 2.7 8.1 6.9Z"/><path stroke-width="1.1" opacity="0.62" d="m10.4 17.3 4.8 3.5"/><path fill="currentColor" fill-opacity="0.15" d="M24.6 10.7c-4.1 1.1-5 4.1-1.4 7.2 3.7-1.8 4.3-4.8 1.4-7.2Z"/><path fill="currentColor" fill-opacity="0.15" d="M20 27.8c1.7-3.6 5.3-4.7 8.3-2.5-1.8 3.4-5.2 4.3-8.3 2.5Z"/><path stroke-width="1.1" opacity="0.62" d="m21 27.4 4.7-1.4"/>"#
);
seed!(
    SEED_PLOT,
    r#"<path fill="currentColor" fill-opacity="0.15" d="m4 20 12-5 12 5-12 7-12-7Z"/><path opacity="0.42" d="M4 24.5 16 31l12-6.5"/><path d="M11 20v-8m0 4c-4 0-5-3-5-5 4 0 5 2 5 5Zm0-3c0-4 2-6 6-6 0 4-2 6-6 6Zm10 8v-7m0 3c0-4 2-5 5-5 0 3-2 5-5 5Z"/>"#
);
seed!(SEED_UNKNOWN, r#"<circle cx="16" cy="16" r="8"/>"#);

/// The icon a module's script names, such as `"garden"` for [`GARDEN`]: the static's name in
/// lower case, with dashes for underscores.
pub fn named(name: &str) -> Option<&'static Icon> {
    Some(match name {
        "chevron-down" => &CHEVRON_DOWN,
        "back" => &BACK,
        "forward" => &FORWARD,
        "eye" => &EYE,
        "check" => &CHECK,
        "garden" => &GARDEN,
        "ledger" => &LEDGER,
        "automations" => &AUTOMATIONS,
        "commands" => &COMMANDS,
        "queue-flow" => &QUEUE_FLOW,
        "desktop-flow" => &DESKTOP_FLOW,
        "machines" => &MACHINES,
        "artifact" => &ARTIFACT,
        "collapse" => &COLLAPSE,
        "expand" => &EXPAND,
        "bell" => &BELL,
        "asks" => &ASKS,
        "home" => &HOME,
        "settings" => &SETTINGS,
        "refresh" => &REFRESH,
        "refresh-failed" => &REFRESH_FAILED,
        "rate-limited" => &RATE_LIMITED,
        "pencil" => &PENCIL,
        "trash" => &TRASH,
        "context" => &CONTEXT,
        "attention" => &ATTENTION,
        "keyboard" => &KEYBOARD,
        "board" => &BOARD,
        "notebook" => &NOTEBOOK,
        "agent" => &AGENT,
        "terminal" => &TERMINAL,
        "markdown" => &MARKDOWN,
        "browser" => &BROWSER,
        "devtools" => &DEVTOOLS,
        "extensions" => &EXTENSIONS,
        "editor" => &EDITOR,
        "recent" => &RECENT,
        "opened" => &OPENED,
        "folder" => &FOLDER,
        "repo" => &REPO,
        "plus" => &PLUS,
        "repository" => &REPOSITORY,
        "clone" => &CLONE,
        "route" => &ROUTE,
        "pin" => &PIN,
        "star" => &STAR,
        "star-solid" => &STAR_SOLID,
        "main-branch" => &MAIN_BRANCH,
        "branch" => &BRANCH,
        "stop" => &STOP,
        "stop-solid" => &STOP_SOLID,
        "arrow-up" => &ARROW_UP,
        "play" => &PLAY,
        "pause" => &PAUSE,
        "full-screen" => &FULL_SCREEN,
        "leave-full-screen" => &LEAVE_FULL_SCREEN,
        "video" => &VIDEO,
        "queue-add" => &QUEUE_ADD,
        "steer" => &STEER,
        "brain" => &BRAIN,
        "plug" => &PLUG,
        "skill" => &SKILL,
        "slash" => &SLASH,
        "copy" => &COPY,
        "download" => &DOWNLOAD,
        "machine" => &MACHINE,
        "elsewhere" => &ELSEWHERE,
        "delete" => &DELETE,
        "frame-out" => &FRAME_OUT,
        "frame-in" => &FRAME_IN,
        "focus-agent" => &FOCUS_AGENT,
        "focus-document" => &FOCUS_DOCUMENT,
        "unfocus" => &UNFOCUS,
        "pop-out" => &POP_OUT,
        "bring-back" => &BRING_BACK,
        "review-notes" => &REVIEW_NOTES,
        "annotation-delete" => &ANNOTATION_DELETE,
        "annotation-comment" => &ANNOTATION_COMMENT,
        "annotation-cancel" => &ANNOTATION_CANCEL,
        "annotation-label" => &ANNOTATION_LABEL,
        "crew-sun" => &CREW_SUN,
        "needs-you" => &NEEDS_YOU,
        "failed" => &FAILED,
        "done" => &DONE,
        "working" => &WORKING,
        "file" => &FILE,
        "plan" => &PLAN,
        "alert-note" => &ALERT_NOTE,
        "alert-tip" => &ALERT_TIP,
        "alert-important" => &ALERT_IMPORTANT,
        "alert-warning" => &ALERT_WARNING,
        "alert-caution" => &ALERT_CAUTION,
        "disclose-open" => &DISCLOSE_OPEN,
        "disclose-closed" => &DISCLOSE_CLOSED,
        "search" => &SEARCH,
        "chief" => &CHIEF,
        "moon" => &MOON,
        "flag" => &FLAG,
        "overview" => &OVERVIEW,
        "grip" => &GRIP,
        _ => return None,
    })
}

/// The drawing of a seed in `status`, or of a plot.
pub fn seed(status: &str) -> &'static Icon {
    match status {
        "planted" => &SEED_PLANTED,
        "growing" => &SEED_GROWING,
        "parked" => &SEED_PARKED,
        "harvested" => &SEED_HARVESTED,
        "withered" => &SEED_WITHERED,
        "plot" => &SEED_PLOT,
        _ => &SEED_UNKNOWN,
    }
}

macro_rules! state {
    ($name:ident, $body:expr) => {
        pub static $name: Icon = Icon {
            name: concat!("attn-", stringify!($name)),
            view: 8.0,
            body: $body,
        };
    };
}

state!(
    STATE_DOT,
    r#"<circle cx="4" cy="4" r="4" fill="currentColor"/>"#
);
state!(
    STATE_RING,
    r#"<circle cx="4" cy="4" r="3.25" fill="none" stroke="currentColor" stroke-width="1.5"/>"#
);
state!(
    STATE_STRUCK,
    r#"<circle cx="4" cy="4" r="2.75" fill="none" stroke="currentColor" stroke-width="1.2"/><path d="M.6 7.4 7.4.6" stroke="currentColor" stroke-width="1.2" stroke-linecap="round"/>"#
);

macro_rules! stroked {
    ($name:literal, $body:literal) => {
        Icon {
            name: $name,
            view: 16.0,
            body: concat!(
                r#"<g fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round">"#,
                $body,
                "</g>"
            ),
        }
    };
}

pub static ROLE_CHAIN: Icon = stroked!(
    "role-chain",
    r#"<circle cx="4" cy="3" r="2"/><circle cx="4" cy="13" r="2"/><circle cx="12" cy="3" r="2"/><path d="M4 5v6m0-3h4a4 4 0 0 0 4-4"/>"#
);
/// The marks attn draws for a delegation role or a crew member, by the name a role or member gives.
pub static ROLES: [(&str, Icon); 9] = [
    (
        "search",
        stroked!(
            "role-search",
            r#"<circle cx="7" cy="7" r="4"/><path d="m10 10 4 4"/>"#
        ),
    ),
    (
        "diamond",
        stroked!("role-diamond", r#"<path d="m8 1 7 7-7 7-7-7Z"/>"#),
    ),
    (
        "code",
        stroked!(
            "role-code",
            r#"<path d="m5 4-4 4 4 4m6-8 4 4-4 4M9 2 7 14"/>"#
        ),
    ),
    (
        "arrow",
        stroked!("role-arrow", r#"<path d="M3 13 13 3M4 3h9v9"/>"#),
    ),
    (
        "list",
        stroked!(
            "role-list",
            r#"<path d="M6 4h8M6 8h8M6 12h8M2 4h1M2 8h1M2 12h1"/>"#
        ),
    ),
    (
        "bug",
        stroked!(
            "role-bug",
            r#"<rect x="4" y="5" width="8" height="9" rx="4"/><path d="m5 2 2 3m4-3-2 3M1 7h3m8 0h3M1 11h3m8 0h3M8 6v7"/>"#
        ),
    ),
    (
        "spark",
        stroked!(
            "role-spark",
            r#"<path d="m8 1 2 5 5 2-5 2-2 5-2-5-5-2 5-2Z"/>"#
        ),
    ),
    (
        "circle",
        stroked!("role-circle", r#"<circle cx="8" cy="8" r="6"/>"#),
    ),
    (
        "layers",
        stroked!(
            "role-layers",
            r#"<path d="M8 2 14 5 8 8 2 5Z M2 8l6 3 6-3M2 11l6 3 6-3"/>"#
        ),
    ),
];

/// A role mark by its name, such as `spark`, or `chain` for an agent in an agent chain with no role.
pub fn role(name: &str) -> Option<&'static Icon> {
    match name {
        "chain" => Some(&ROLE_CHAIN),
        _ => ROLES.iter().find(|(n, _)| *n == name).map(|(_, icon)| icon),
    }
}
