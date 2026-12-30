//! Luau scripts that build Rune UI.
//!
//! A [`Script`] is one sandboxed Luau VM. Its `init.luau` returns a module whose `render(view)`
//! builds nodes with `@rune/ui`:
//!
//! ```luau
//! --!strict
//! local ui = require("@rune/ui")
//! local count = 0
//! return {
//!     render = function(view)
//!         return ui.col({ pad = 16, gap = 8 }, {
//!             ui.text(`Pressed {count} times`),
//!             ui.row({ key = "inc", px = 10, py = 4, radius = 6, fill = "control-off",
//!                 onPress = function() count += 1 end }, { "Press" }),
//!         })
//!     end,
//! }
//! ```
//!
//! - **Nodes** are built straight into `rune::El`s by C functions, with no Lua tables or tree
//!   diff in between. `view:Memo(key, version, build)` reuses a subtree without calling `build`;
//!   `ui.virtualList` is `El::virtual_rows`, calling `renderRow(i)` only for rows entering the
//!   window.
//! - **`task`** (`spawn`, `defer`, `delay`, `wait`, `cancel`) runs on the frame clock the app's
//!   `poll` receives; an idle script never enters its VM. A host's **`Signal`** has `Connect`,
//!   `Once` and `Wait`; a `ScriptSignal` adds `Fire` and `Version`. Connections run as tasks.
//! - **Errors never panic**: a failed render shows an error card, a failed task is logged, and a
//!   watchdog stops any entry that uses more than 250 ms of its thread's CPU time.
//! - **Hot reload**: [`Script::reload`] swaps the VM, carrying `saveHotState()` into `loadHotState(state)`.

#![expect(
    clippy::disallowed_methods,
    reason = "the scripts' ui library: it sets on Rune's elements what a script's props say"
)]

use attn_features as _;

mod card;
pub mod clock;
mod data;
mod error;
mod functions;
pub mod input_tag;
mod keys;
mod limits;
mod options;
mod require;
mod rows_seen;
mod script;
mod scroll;
mod sources;
mod task;
mod ui;
mod vm;
mod watchdog;
mod workers;

#[cfg(test)]
mod around_tests;
#[cfg(test)]
mod hostile_tests;
#[cfg(test)]
mod keys_tests;
#[cfg(test)]
mod limits_tests;
#[cfg(test)]
mod live_tests;
#[cfg(test)]
mod syntax_tests;

pub use data::Data;
pub use error::ErrorKind;
pub use error::ScriptError;
pub use mlua;
pub use options::ScriptOptions;
pub use options::Shadows;
pub use rows_seen::{Row, Rows};
pub use script::LogLevel;
pub use script::LogLine;
pub use script::Metrics;
pub use script::Reload;
pub use script::Script;
pub use sources::Compiled;
pub use sources::ENTRY;
pub use sources::Sources;
pub use ui::Palette;
pub use ui::default_palette;
pub use ui::host::Handler;
pub use ui::host::HostNode;
pub use ui::host::NodeArgs;
pub use ui::host::Press;
pub use ui::host::Prop;
pub use ui::props::prop_names;
pub use vm::Host;
pub use workers::Completer;
pub use workers::spawn_blocking;
