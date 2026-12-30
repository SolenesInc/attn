use attn_features as _;

pub mod bus;
pub mod cancel;
pub mod clock;
pub mod db;
pub mod docstore;
pub mod files;
pub mod gojson;
pub mod golang;
pub mod keyed;
pub mod lifetime;
pub mod panics;
pub mod pausepoint;
pub mod process;
pub mod queue;
pub mod random;
pub mod realtime;
pub mod receive;
pub mod snapshots;
pub mod socket;
pub mod yaml;

pub use cancel::{CancelCtx, CancelGuard, CtxError};
pub use clock::{Clock, Hold, Timer};
pub use db::Database;
pub use keyed::{Answered, KeyedGuard, KeyedLocks, KeyedOrder, Runner};
pub use lifetime::{Held, Lifetime};
pub use queue::{ClientQueue, Lane, Offer, Outbox};

pub type BoxFuture<T> = std::pin::Pin<Box<dyn Future<Output = T> + Send + 'static>>;
