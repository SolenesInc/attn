use std::time::SystemTime;

use attn_rt::BoxFuture;

use super::Job;

/// Names one job.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Which {
    Id(String),
    /// An empty key names none.
    Key {
        kind: String,
        unique_key: String,
    },
}

impl Which {
    pub fn id(id: &str) -> Which {
        Which::Id(id.into())
    }

    pub fn key(kind: &str, unique_key: &str) -> Which {
        Which::Key {
            kind: kind.into(),
            unique_key: unique_key.into(),
        }
    }
}

/// Gets the job as it is now, when there is one, and returns what to save. None leaves it as it is.
pub type Change = Box<dyn FnOnce(Option<Job>) -> Result<Option<Job>, String> + Send>;

/// Keeps the queue. Each call runs to its end once it is made.
pub trait Store: Send + Sync {
    fn init(&self) -> BoxFuture<Result<(), String>>;

    /// Returns the token that releases it. Refuses when another runner holds it.
    fn acquire_lock(&self) -> BoxFuture<Result<String, String>>;
    fn release_lock(&self, token: String) -> BoxFuture<()>;

    /// Reads the job and saves what the change makes of it in one transaction. Returns the job that it saved.
    fn change(&self, which: Which, change: Change) -> BoxFuture<Result<Option<Job>, String>>;

    /// The same for every job that is marked as running, all in one transaction. Returns how many there were.
    fn change_running(
        &self,
        change: Box<dyn FnMut(Job) -> Job + Send>,
    ) -> BoxFuture<Result<usize, String>>;

    fn load(&self, id: &str) -> BoxFuture<Result<Option<Job>, String>>;
    fn load_by_key(&self, kind: &str, unique_key: &str) -> BoxFuture<Result<Option<Job>, String>>;
    fn delete(&self, id: &str) -> BoxFuture<Result<(), String>>;
    fn list(&self) -> BoxFuture<Result<Vec<Job>, String>>;

    /// The jobs that may run now, the most urgent first.
    fn eligible(&self, now: SystemTime, limit: usize) -> BoxFuture<Result<Vec<Job>, String>>;
    fn next_scheduled(&self) -> BoxFuture<Result<Option<SystemTime>, String>>;

    /// Removes the jobs that were done before then, and returns how many.
    fn trim_done(&self, cutoff: SystemTime) -> BoxFuture<Result<usize, String>>;
}
