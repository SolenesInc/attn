use attn_machine::supervise::exit_of;
use attn_rt::Lifetime;
use tokio::process::Child;

/// A host that is not ready. Dropping it asks the host to end, unless the host was seen to end: from then on its number
/// may be another's.
pub struct Starting(Option<Child>);

impl Drop for Starting {
    fn drop(&mut self) {
        if let Some(pid) = self.pid() {
            unsafe { libc::kill(pid, libc::SIGTERM) };
        }
    }
}

impl Starting {
    pub fn new(child: Child) -> Starting {
        Starting(Some(child))
    }

    pub fn pid(&self) -> Option<i32> {
        let pid = self.0.as_ref().and_then(Child::id);
        pid.and_then(|pid| i32::try_from(pid).ok())
    }

    /// Waits for the host to end, and returns why it failed, or nothing.
    pub async fn ended(&mut self) -> String {
        match &mut self.0 {
            Some(child) => exit_of(&child.wait().await).error,
            None => String::new(),
        }
    }

    /// The host outlives the daemon. While the daemon runs, it collects the host when that ends.
    pub fn leave_running(
        mut self,
        life: &Lifetime,
        name: &'static str,
        ended: impl FnOnce(String) + Send + 'static,
    ) {
        let Some(mut child) = self.0.take() else {
            return;
        };
        let stopped = life.done().clone();
        life.go(name, async move {
            tokio::select! {
                () = stopped.cancelled() => {}
                exit = child.wait() => ended(exit_of(&exit).error),
            }
        });
    }
}
