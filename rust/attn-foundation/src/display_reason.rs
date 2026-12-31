//! Opaque human-facing error text that cannot be matched as `&str`.
//!
//! ```compile_fail
//! use attn_foundation::DisplayReason;
//! let reason = DisplayReason::from("session not found");
//! let _ = reason.contains("session not found");
//! ```
//!
//! ```compile_fail
//! use attn_foundation::DisplayReason;
//! let reason = DisplayReason::from("flag provided but not defined");
//! let _ = reason.starts_with("flag provided");
//! ```
//!
//! ```compile_fail
//! use attn_foundation::DisplayReason;
//! let reason = DisplayReason::from("some error");
//! let _: &str = &*reason;
//! ```
//!
//! ```compile_fail
//! use attn_foundation::DisplayReason;
//! let reason = DisplayReason::from("some error");
//! let _: &str = reason.as_ref();
//! ```

pub use attn_protocol::DisplayReason;
