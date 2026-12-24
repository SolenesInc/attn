use std::time::SystemTime;

use attn_rt::BoxFuture;

use super::Job;

/// Keeps the queue. Each call runs to its end once it is made.
pub trait Store: Send + Sync {
    fn init(&self) -> BoxFuture<Result<(), String>>;

    /// Returns the token that releases it. Refuses when another runner holds it.
    fn acquire_lock(&self) -> BoxFuture<Result<String, String>>;
    fn release_lock(&self, token: String) -> BoxFuture<()>;

    /// Queues the jobs that ran when the daemon went away, and returns how many.
    fn recover_orphans(&self, now: SystemTime) -> BoxFuture<Result<usize, String>>;

    fn load(&self, id: &str) -> BoxFuture<Result<Option<Job>, String>>;
    fn load_by_key(&self, kind: &str, unique_key: &str) -> BoxFuture<Result<Option<Job>, String>>;
    fn save(&self, job: &Job) -> BoxFuture<Result<(), String>>;
    fn delete(&self, id: &str) -> BoxFuture<Result<(), String>>;
    fn list(&self) -> BoxFuture<Result<Vec<Job>, String>>;

    /// The jobs that may run now, the most urgent first.
    fn eligible(&self, now: SystemTime, limit: usize) -> BoxFuture<Result<Vec<Job>, String>>;
    fn next_scheduled(&self) -> BoxFuture<Result<Option<SystemTime>, String>>;

    /// Removes the jobs that were done before then, and returns how many.
    fn trim_done(&self, cutoff: SystemTime) -> BoxFuture<Result<usize, String>>;
}
