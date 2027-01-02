//! Which programs of agents the kernel ended, because a limit or the whole machine ran out of memory.

use std::collections::{HashMap, HashSet};
use std::io;
use std::process::Stdio;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use attn_rt::files::{self, Fs};
use attn_rt::process;
use attn_rt::realtime::{io_timeout, wall_now};
use inotify::{EventMask, EventOwned, Inotify, WatchDescriptor, WatchMask, Watches};
use tokio::io::Interest;
use tokio::io::unix::AsyncFd;

use super::super::{Ended, EndedBy, Hit, Met};

const BUFFER: usize = 16 << 10;

// A tripwire for a journal that hangs. Receipt: s-a94475.
const LOG_WITHIN: Duration = Duration::from_secs(10);

// The kernel writes its log just before the counters that wake the watch.
const LOG_BEFORE: Duration = Duration::from_secs(2);

pub(super) struct Hits {
    feed: Feed,
    watches: Watches,
    scopes: HashMap<WatchDescriptor, Watched>,
    woken: HashSet<WatchDescriptor>,
    began: Option<SystemTime>,
}

struct Watched {
    root: i32,
    scope: String,
    cgroup: String,
    limit: Option<u64>,
    told: Counters,
    seen: Counters,
    is_hit: bool,
}

/// An agent in its scope.
pub(super) struct Placed {
    pub root: i32,
    pub scope: String,
    pub cgroup: String,
    pub limit: Option<u64>,
    pub is_new: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Counters {
    ended: u64,
    over_own: u64,
    over_below: u64,
    over_shared: u64,
}

struct Feed {
    inotify: AsyncFd<Inotify>,
    buffer: Vec<u8>,
}

impl Feed {
    /// Cancel safe: events are taken only by the call that returns them.
    async fn next(&mut self) -> io::Result<Vec<EventOwned>> {
        let buffer = &mut self.buffer;
        let read = self.inotify.async_io_mut(Interest::READABLE, |inotify| {
            let events = inotify.read_events(buffer)?;
            Ok(events.map(|event| event.to_owned()).collect())
        });
        read.await
    }
}

impl Hits {
    pub fn open() -> io::Result<Hits> {
        let inotify = Inotify::init()?;
        Ok(Hits {
            watches: inotify.watches(),
            feed: Feed {
                inotify: unsafe { AsyncFd::register_with_interest(inotify, Interest::READABLE) }?,
                buffer: vec![0; BUFFER],
            },
            scopes: HashMap::new(),
            woken: HashSet::new(),
            began: None,
        })
    }

    /// Watches these agents from now on, and forgets those that are gone.
    pub async fn follow(&mut self, placed: Vec<Placed>) -> io::Result<()> {
        let mut new: HashMap<String, Placed> = placed
            .into_iter()
            .map(|placed| (placed.cgroup.clone(), placed))
            .collect();
        let mut gone = Vec::new();
        for (watch, watched) in &mut self.scopes {
            match new.remove(&watched.cgroup) {
                Some(placed) => watched.limit = placed.limit,
                None if watched.is_hit => {}
                None => gone.push(watch.clone()),
            }
        }
        for watch in gone {
            self.scopes.remove(&watch);
            // The kernel drops the watch of a cgroup that is gone by itself.
            let _ = self.watches.remove(watch);
        }
        let mut watches = self.watches.clone();
        let added = files::run(move |fs| {
            let add = |placed: Placed| {
                let file = format!("{}/memory.events", folder(&placed.cgroup));
                let watch = watches.add(file, WatchMask::MODIFY)?;
                let seen = counters(fs, &placed.cgroup)?;
                // A new scope can have been hit since it was made.
                let told = Counters {
                    over_shared: seen.over_shared,
                    ..if placed.is_new {
                        Counters::default()
                    } else {
                        seen
                    }
                };
                let watched = Watched {
                    root: placed.root,
                    scope: placed.scope,
                    cgroup: placed.cgroup,
                    limit: placed.limit,
                    told,
                    seen,
                    is_hit: false,
                };
                Ok((watch, watched))
            };
            new.into_values().map(add).collect::<Vec<io::Result<_>>>()
        });
        let mut failed = Ok(());
        for added in added.await {
            match added {
                Ok((watch, watched)) => {
                    self.woken.insert(watch.clone());
                    self.scopes.insert(watch, watched);
                }
                Err(err) if err.kind() == io::ErrorKind::NotFound => {}
                Err(err) => failed = Err(err),
            }
        }
        failed
    }

    /// The root process of an agent, each time that the kernel ended programs of it. Cancel safe.
    pub async fn next(&mut self) -> io::Result<i32> {
        loop {
            while let Some(watch) = self.woken.iter().next().cloned() {
                let mut before = 0;
                if let Some(watched) = self.scopes.get(&watch) {
                    before = watched.seen.ended;
                    let cgroup = watched.cgroup.clone();
                    let seen = files::run(move |fs| counters(fs, &cgroup)).await;
                    if let (Ok(seen), Some(watched)) = (seen, self.scopes.get_mut(&watch)) {
                        watched.seen = seen;
                    }
                }
                self.woken.remove(&watch);
                if let Some(watched) = self.scopes.get_mut(&watch)
                    && watched.seen.ended > watched.told.ended
                    && (watched.seen.ended > before || !watched.is_hit)
                {
                    watched.is_hit = true;
                    self.began.get_or_insert_with(wall_now);
                    return Ok(watched.root);
                }
            }
            for event in self.feed.next().await? {
                match event.mask.contains(EventMask::Q_OVERFLOW) {
                    true => self.woken.extend(self.scopes.keys().cloned()),
                    false => drop(self.woken.insert(event.wd)),
                }
            }
        }
    }

    /// What the kernel ended since the last call.
    pub async fn take(&mut self) -> Vec<Hit> {
        let began = self.began.take().unwrap_or_else(wall_now);
        let log = kernel_log(began - LOG_BEFORE).await;
        let mut hits = Vec::new();
        for watched in self.scopes.values_mut().filter(|watched| watched.is_hit) {
            let cgroup = watched.cgroup.clone();
            let (seen, on_memory_disks) = files::run(move |fs| {
                let seen = counters(fs, &cgroup);
                (seen, shared_memory(fs, &cgroup).unwrap_or_default())
            })
            .await;
            watched.seen = seen.unwrap_or(watched.seen);
            watched.is_hit = false;
            let (told, seen) = (watched.told, watched.seen);
            watched.told = seen;
            let met = match () {
                () if seen.over_own > told.over_own => Met::Agent,
                // A limit that the agent gave a part of its programs itself.
                () if seen.over_below > told.over_below => continue,
                () if seen.over_shared > told.over_shared => Met::Shared,
                () => Met::Machine,
            };
            hits.push(Hit {
                root: watched.root,
                limit: watched.limit,
                met,
                count: seen.ended - told.ended,
                largest: largest(&log, &watched.scope),
                on_memory_disks,
                by: EndedBy::Kernel,
            });
        }
        hits
    }
}

fn folder(cgroup: &str) -> String {
    format!("/sys/fs/cgroup{cgroup}")
}

fn counters(fs: &Fs, cgroup: &str) -> io::Result<Counters> {
    let read = |cgroup: &str, file: &str, name: &str| {
        value(fs, &format!("{}/{file}", folder(cgroup)), name)
    };
    let (slice, _) = cgroup.rsplit_once('/').unwrap_or_default();
    Ok(Counters {
        ended: read(cgroup, "memory.events", "oom_kill")?,
        over_own: read(cgroup, "memory.events.local", "oom")?,
        over_below: read(cgroup, "memory.events", "oom")?,
        over_shared: read(slice, "memory.events.local", "oom")?,
    })
}

fn shared_memory(fs: &Fs, cgroup: &str) -> io::Result<u64> {
    value(fs, &format!("{}/memory.stat", folder(cgroup)), "shmem")
}

fn value(fs: &Fs, file: &str, name: &str) -> io::Result<u64> {
    let raw = fs.read(file)?;
    let text = String::from_utf8_lossy(&raw);
    let found = text
        .lines()
        .filter_map(|line| line.split_once(' '))
        .find(|(key, _)| *key == name);
    Ok(found
        .and_then(|(_, value)| value.trim().parse().ok())
        .unwrap_or_default())
}

/// Empty when this user may not read it.
async fn kernel_log(since: SystemTime) -> String {
    let since = since.duration_since(UNIX_EPOCH).unwrap_or_default();
    let mut journal = process::command("journalctl");
    journal
        .args(["-k", "-o", "cat", "--no-pager"])
        .arg(format!("--since=@{}", since.as_secs()))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    let read = io_timeout(LOG_WITHIN, async {
        let journal = process::spawn(LOG_WITHIN, journal).await?;
        journal.wait_with_output().await
    });
    match read.await {
        Ok(Ok(printed)) => String::from_utf8_lossy(&printed.stdout).into_owned(),
        _ => String::new(),
    }
}

/// The largest program of the scope that the log says was ended.
fn largest(log: &str, scope: &str) -> Option<Ended> {
    let of_scope = log
        .lines()
        .filter(|line| line.starts_with("oom-kill:"))
        .filter(|line| field(line, "task_memcg=").is_some_and(|group| is_in(group, scope)))
        .filter_map(|line| field(line, "pid="));
    let of_scope: HashSet<&str> = of_scope.collect();
    let ended = log.lines().filter_map(|line| {
        let (_, said) = line.split_once("Killed process ")?;
        let (pid, said) = said.split_once(" (")?;
        let (name, sizes) = said.rsplit_once(") total-vm:")?;
        of_scope.contains(pid).then(|| Ended {
            name: name.into(),
            memory: ["anon-rss:", "file-rss:", "shmem-rss:"]
                .into_iter()
                .filter_map(|kind| field(sizes, kind)?.strip_suffix("kB")?.parse::<u64>().ok())
                .sum::<u64>()
                * 1024,
        })
    });
    ended.max_by_key(|ended| ended.memory)
}

fn is_in(cgroup: &str, scope: &str) -> bool {
    cgroup.split('/').any(|part| part == scope)
}

fn field<'a>(line: &'a str, name: &str) -> Option<&'a str> {
    let mut parts = line.split([',', ' ']);
    parts.find_map(|part| part.strip_prefix(name))
}
