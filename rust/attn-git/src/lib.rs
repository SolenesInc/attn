//! Runs git and talks to GitHub: Go's internal/git, prreadiness, github, foldertrust and daemon/internal/checkout.
//!
//! Await each call to its end. Go runs a function to its end, and a dropped future here stops between two steps and kills
//! the git that it started, as a crash of the daemon would. To stop a call, cancel its context.
//!
//! Two kinds of text come from git and the disk. Folders, branches and commits are `String`, and a byte that is not UTF-8
//! becomes U+FFFD, as it does in Go once the daemon writes the name as JSON. A path inside a repository is a `BString`,
//! because files are saved, hashed and removed by it.
//!
//! Every look at a checkout, a clone or a folder with clones runs on `files::outside`, because the user names those and
//! they can lie on a disk that never answers. Only the temporary index and the search for git stay on `files::run`.
//!
//! Nothing is left out. These things differ from Go:
//! - A folder whose name is not UTF-8 is not found again by its name, where Go finds it until the name went through JSON.
//! - Errors keep Go's words up to the ones of the system, or of the reader of JSON, dates and HTTP, which are this side's
//!   own.
//! - Lists that Go gives in the random order of a map come in a fixed order.
//! - A time that GitHub sends with an offset is written in UTC. GitHub sends UTC.
//! - A file in the checkout never vouches for itself, also not through a link that is written in other letters than the
//!   disk's, which Go misses on a Mac.
//! - Requests to GitHub name the user agent `attn`, where Go says Go-http-client.
//! - Requests to GitHub use HTTP/1.1, where Go takes HTTP/2 when GitHub offers it. An HTTP/2 connection outlives a
//!   request that fails, and the library does not tell that it was reset, so what may be sent again cannot be told.
//! - A host that takes a connection and never ends the TLS handshake is given up after the 30 s of the whole request, not
//!   after 10 s.
//! - The token goes only to the host, port and scheme it was meant for when GitHub redirects, where Go also gives it to
//!   the host's other ports and to its subdomains.
//! - An answer of GitHub or gh that nests more than 128 levels is an error, where Go reads 10,000. The shape of theirs is
//!   fixed and shallow.
//! - A PUT that GitHub redirects with 301 or 302 stays a PUT, where Go asks the new address with a GET and takes the answer
//!   for a merge. GitHub redirects a PUT with 307, which both follow with a PUT.
//! - `ALL_PROXY` counts for requests to GitHub, and a proxy is used for the loopback address too, unless `NO_PROXY` names it.
//! - Behind `ATTN_MOCK_GH_GATEWAY` no redirect is followed. Only tests set it.
//!
//! `golang.org/x/time/rate` is replaced by the one thing attn uses of it, a token bucket with a reservation that can be
//! given back (`github/limiter.rs`). `gqlparser` decided one question, whether a request that failed may be sent again.
//! The first word of a document answers it (`github/client.rs`, only_reads).
//!
//! Go holds one lock while it waits: `CloneIndex.Scan` keeps its mutex while it reads the disk, so that two scans do not
//! read the same folders twice. Here that is a lock of tokio which goes with the scan to the thread that reads. The locks
//! of the GitHub client and of the registry are never held across an await. The one pool of connections has a lock of
//! tokio that is held while a pool is made, so that requests which start together share it.

pub mod disk;
mod error;
mod process;

pub mod checkout;
pub mod checkout_coordinator;
pub mod failure;
pub mod foldertrust;
pub mod git;
pub mod git_executor;
pub mod github;
pub mod landing_folder;
pub mod machine_pick;
pub mod native_build_cache;
pub mod prreadiness;
pub mod repository_places;
pub mod worktree_maintenance;

pub use error::{Cause, Error, ExitError, Failed};

pub type Result<T, E = Error> = std::result::Result<T, E>;
