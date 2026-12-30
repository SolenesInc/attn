//! How a bridge shares a way whose speed and length are given: on the clock of the test, with nothing else on the machine to
//! wait for. The clock stands from the start of each test and moves only when everything waits: tokio counts its timers in
//! whole milliseconds from there, so a clock stopped later gives other times in each run.
#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]
#![expect(
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "pace test prints benchmark and diagnostic output"
)]
#![expect(clippy::unwrap_used, reason = "integration test helpers")]

mod way;

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use attn_links::bridge::{
    ATTACH_CHANNEL, AttachRequest, Attached, Build, BulkStream, Conn, DialConfig, Handler,
    Handlers, Identity, Opened, Route, ServerConfig, answer, dial, serve_conn,
};
use attn_rt::{Clock, Lifetime};
use attn_terminals::ptybackend::{AttachInfo, OutputEvent};
use parking_lot::Mutex;
use tokio::sync::{mpsc, oneshot};
use tokio::time::Instant;
use way::Way;

const TERMINAL_EVENT: usize = 48 << 10;
const CHUNK: usize = 32 << 10;
const SMALL_FILE: usize = 8_000;
/// Past the 5 s for which the pace remembers what it measured.
const FORGOTTEN: Duration = Duration::from_secs(6);
/// Short of the minute after which a bridge counts as lost: heartbeats go by the real clock, which hardly moves here.
const WATCHED: Duration = Duration::from_secs(40);
const TYPED: usize = 100;
const TYPED_EVERY: Duration = Duration::from_millis(30);

fn machine(name: &str) -> Identity {
    Identity {
        daemon_id: format!("d-{name}"),
        name: name.into(),
        instance: "test".into(),
        build: Build {
            version: "1.0.0".into(),
            source_fingerprint: "same".into(),
            protocol_version: "1".into(),
        },
        ..Identity::default()
    }
}

/// What the terminals of the outpost print, by their names.
type Screens = Arc<Mutex<HashMap<String, mpsc::Sender<OutputEvent>>>>;

fn printed(data: Vec<u8>) -> OutputEvent {
    OutputEvent::Output { data, seq: 1 }
}

struct Pair {
    life: Lifetime,
    home: Conn,
    _outpost: Conn,
    _dir: tempfile::TempDir,
    files: mpsc::UnboundedReceiver<BulkStream>,
    screens: Screens,
}

/// A home and an outpost that takes files, answers keys and shows terminals.
async fn joined(way: &Way) -> Pair {
    let (life, dir) = (Lifetime::new(), tempfile::tempdir().unwrap());
    let (near, far) = way.ends();
    let (tell_file, files) = mpsc::unbounded_channel();
    let takes: Handler = Arc::new(move |conn, incoming| {
        let (channel, requests) = incoming.accept();
        let _ = tell_file.send(conn.bulk(conn.ctx(), channel, requests));
        Box::pin(async {})
    });
    let screens = Screens::default();
    let echoes = screens.clone();
    let answers: Handler = Arc::new(move |conn, incoming| {
        let echo = echoes.lock().get("echo").cloned();
        Box::pin(async move {
            answer(conn.ctx(), incoming, async |_, _| {
                if let Some(echo) = echo {
                    let _ = echo.send(printed(b"echo".to_vec())).await;
                }
                Ok::<(), String>(())
            })
            .await;
        })
    });
    let (serving, shows) = (life.clone(), screens.clone());
    let attaches: Handler = Arc::new(move |conn, incoming| {
        let shows = shows.clone();
        serving.go("testTerminal", async move {
            let ctx = conn.ctx().clone();
            let shown = conn.serve_attach(&ctx, incoming, async |asked| {
                let (screen, events) = mpsc::channel(1);
                shows.lock().insert(asked.terminal, screen);
                Ok(Opened {
                    info: AttachInfo::default(),
                    events,
                    close: Box::pin(async {}),
                })
            });
            let _ = shown.await;
        });
        Box::pin(async {})
    });
    let handlers: Handlers = HashMap::from([
        ("file".into(), takes),
        ("key".into(), answers),
        (ATTACH_CHANNEL.into(), attaches),
    ]);
    let cfg = ServerConfig {
        life: life.clone(),
        clock: Clock::default(),
        host_key_path: dir.path().join("key"),
        own: Arc::new(|| Box::pin(async { machine("outpost") })),
        admit: None,
        before_answer: None,
        on_error: Some(Arc::new(|err| eprintln!("not served: {err}"))),
        handlers,
    };
    let (tell, joined) = oneshot::channel();
    let tell = Mutex::new(Some(tell));
    let ctx = life.ctx().clone();
    life.go("testServe", async move {
        let took = Arc::new(move |conn: Conn| -> attn_rt::BoxFuture<()> {
            let _ = tell.lock().take().unwrap().send(conn);
            Box::pin(async {})
        });
        let _ = serve_conn(&ctx, far, cfg, took).await;
    });
    let dialed = DialConfig {
        life: life.clone(),
        clock: Clock::default(),
        conn: near,
        pin: None,
        own: machine("home"),
        check_host_key: None,
        handlers: HashMap::new(),
        handlers_after: None,
        recognize: None,
        claimed: String::new(),
    };
    let (home, _) = dial(life.ctx(), dialed).await.unwrap();
    let outpost = joined.await.unwrap();
    Pair {
        _outpost: outpost,
        life,
        home,
        _dir: dir,
        files,
        screens,
    }
}

impl Pair {
    /// The two ends of a file that goes from the home to the outpost.
    async fn file(&mut self) -> (BulkStream, BulkStream) {
        let ctx = self.home.ctx();
        let (channel, requests) = self.home.open(ctx, "file", b"").await.unwrap();
        let near = self.home.bulk(ctx, channel, requests);
        (near, self.files.recv().await.unwrap())
    }

    async fn terminal(&self, name: &str) -> (Attached, mpsc::Sender<OutputEvent>) {
        let request = AttachRequest {
            terminal: name.into(),
            ..AttachRequest::default()
        };
        let attached = self.home.attach(self.home.ctx(), request).await.unwrap();
        let screen = self.screens.lock()[name].clone();
        (attached, screen)
    }

    async fn key(&self) {
        let route = Route::default();
        let asked = self.home.call(self.home.ctx(), "key", &(), &route);
        asked.await.unwrap();
    }

    /// The middle one of the times that keys take which are typed at a steady pace.
    async fn typing(&self) -> Duration {
        let (tell, mut took) = mpsc::unbounded_channel();
        for _ in 0..TYPED {
            tokio::time::sleep(TYPED_EVERY).await;
            let (home, tell) = (self.home.clone(), tell.clone());
            self.life.go("testKey", async move {
                let began = Instant::now();
                let route = Route::default();
                home.call(home.ctx(), "key", &(), &route).await.unwrap();
                let _ = tell.send(began.elapsed());
            });
        }
        let mut times = Vec::new();
        while times.len() < TYPED {
            times.push(took.recv().await.unwrap());
        }
        times.sort();
        times[TYPED / 2]
    }

    async fn end(self) {
        self.home.close().await;
        self.life.end();
        self.life.wait(|_| {}).await;
    }
}

async fn read(from: &BulkStream, bytes: usize) {
    let (mut left, mut chunk) = (bytes, vec![0; CHUNK]);
    while left > 0 {
        let most = left.min(CHUNK);
        left -= from.read(&mut chunk[..most]).await.unwrap();
    }
}

#[derive(Clone, Copy, Debug)]
enum Load {
    File,
    Terminal,
}

/// Counts what arrives of a load that never ends.
async fn loaded(pair: &mut Pair, load: Load) -> Arc<AtomicUsize> {
    let arrived = Arc::new(AtomicUsize::new(0));
    let count = arrived.clone();
    match load {
        Load::File => {
            let (near, far) = pair.file().await;
            pair.life.go("testWrites", async move {
                while near.write(&[0; CHUNK]).await.is_ok() {}
            });
            pair.life.go("testReads", async move {
                let mut chunk = vec![0; CHUNK];
                while let Ok(read @ 1..) = far.read(&mut chunk).await {
                    count.fetch_add(read, Ordering::Relaxed);
                }
            });
        }
        Load::Terminal => {
            let (mut attached, screen) = pair.terminal("flood").await;
            screen.send(printed(vec![b'x'; 8 << 10])).await.unwrap();
            attached.events.recv().await.unwrap();
            attached.stream.acknowledge();
            tokio::time::sleep(Duration::from_secs(3)).await;
            pair.life.go("testPrints", async move {
                let event = printed(vec![b'x'; TERMINAL_EVENT]);
                while screen.send(event.clone()).await.is_ok() {}
            });
            pair.life.go("testWatches", async move {
                while let Some(OutputEvent::Output { data, .. }) = attached.events.recv().await {
                    count.fetch_add(data.len(), Ordering::Relaxed);
                    attached.stream.acknowledge();
                }
            });
        }
    }
    arrived
}

/// Keys beside a load, on a way that may become longer or shorter while it is loaded.
async fn keys_stay_quick(way: Way, load: Load, becomes: Option<Duration>) {
    let mut pair = joined(&way).await;
    let mut idle = pair.typing().await;
    let mut one_way = way.one_way();
    let arrived = loaded(&mut pair, load).await;
    if let Some(becomes) = becomes {
        pair.typing().await;
        way.set_one_way(becomes);
        tokio::time::sleep(FORGOTTEN).await;
        idle = idle - one_way * 2 + becomes * 2;
        one_way = becomes;
    }
    quick_beside(&way, &pair, &arrived, idle, one_way).await;
    pair.end().await;
}

async fn quick_beside(
    way: &Way,
    pair: &Pair,
    arrived: &AtomicUsize,
    idle: Duration,
    one_way: Duration,
) {
    let ms = Duration::from_millis;
    let (began, before) = (Instant::now(), arrived.load(Ordering::Relaxed));
    let typing = pair.typing().await;
    let carried = (arrived.load(Ordering::Relaxed) - before) as f64;
    let used = carried / began.elapsed().as_secs_f64() / way.rate();
    let chunk = Duration::from_secs_f64(CHUNK as f64 / way.rate());
    let allowed = idle + ms(10).max(one_way * 2 * 3 / 10) + chunk;
    println!("idle {idle:?}, loaded {typing:?} of {allowed:?}, used {used:.3}");
    assert!(
        typing <= allowed,
        "a key took {typing:?}, {allowed:?} at most"
    );
    assert!(used >= 0.9, "the load used {used:.3} of the way");
}

fn slow() -> Way {
    Way::new(2e6, Duration::from_millis(15))
}

fn long() -> Way {
    Way::new(10e6, Duration::from_millis(27))
}

#[tokio::test(start_paused = true)]
async fn keys_stay_quick_beside_a_file_on_a_slow_way() {
    keys_stay_quick(slow(), Load::File, None).await;
}

#[tokio::test(start_paused = true)]
async fn keys_stay_quick_beside_a_terminal_on_a_slow_way() {
    keys_stay_quick(slow(), Load::Terminal, None).await;
}

#[tokio::test(start_paused = true)]
async fn keys_stay_quick_beside_a_file_on_a_long_way() {
    keys_stay_quick(long(), Load::File, None).await;
}

#[tokio::test(start_paused = true)]
async fn keys_stay_quick_beside_a_terminal_on_a_long_way() {
    keys_stay_quick(long(), Load::Terminal, None).await;
}

#[tokio::test(start_paused = true)]
async fn keys_stay_quick_beside_a_file_that_arrives_in_batches() {
    let way = slow().batched(Duration::from_millis(16));
    keys_stay_quick(way, Load::File, None).await;
}

#[tokio::test(start_paused = true)]
async fn keys_stay_quick_beside_a_file_on_a_way_that_becomes_shorter() {
    keys_stay_quick(long(), Load::File, Some(Duration::from_millis(13))).await;
}

#[tokio::test(start_paused = true)]
async fn keys_stay_quick_beside_a_terminal_on_a_way_that_becomes_longer() {
    let way = Way::new(10e6, Duration::from_millis(13));
    keys_stay_quick(way, Load::Terminal, Some(Duration::from_millis(27))).await;
}

const ANSWER: usize = 4000;
const WHOLE: usize = 500 * ANSWER;

async fn carry(near: &BulkStream, far: &BulkStream, bytes: usize) {
    let data = vec![0; bytes];
    let (written, ()) = tokio::join!(near.write(&data), read(far, bytes));
    written.unwrap();
}

#[tokio::test(start_paused = true)]
async fn keys_stay_quick_beside_a_file_on_a_way_that_became_slower_while_only_keys_travelled() {
    let way = Way::new(50e6, Duration::from_millis(1));
    let mut pair = joined(&way).await;
    let (near, far) = pair.file().await;
    carry(&near, &far, WHOLE).await;
    way.set_rate(2e6);
    pair.typing().await;
    let idle = pair.typing().await;
    let arrived = loaded(&mut pair, Load::File).await;
    quick_beside(&way, &pair, &arrived, idle, way.one_way()).await;
    pair.end().await;
}

/// Each answer waits for a question, which takes longer to come than the report that the last answer was read.
async fn answers(near: &BulkStream, far: &BulkStream, count: usize) {
    for _ in 0..count {
        tokio::time::sleep(Duration::from_millis(5)).await;
        carry(near, far, ANSWER).await;
    }
}

async fn took(work: impl Future<Output = ()>) -> Duration {
    let began = Instant::now();
    work.await;
    began.elapsed()
}

#[tokio::test(start_paused = true)]
async fn a_file_regains_its_speed_after_its_reader_paused() {
    let mut pair = joined(&Way::new(50e6, Duration::from_millis(1))).await;
    let (near, far) = pair.file().await;
    carry(&near, &far, WHOLE).await;
    let whole = took(carry(&near, &far, WHOLE)).await;

    near.write(&[0; 2 * CHUNK]).await.unwrap();
    tokio::time::sleep(Duration::from_secs(1)).await;
    read(&far, 2 * CHUNK).await;

    answers(&near, &far, 100).await;
    let whole_after = took(carry(&near, &far, WHOLE)).await;
    println!("a file {whole:?}, then {whole_after:?}");
    assert!(whole_after <= whole * 3 / 2);
    pair.end().await;
}

/// What a closed file leaves unread is still on the way.
#[tokio::test(start_paused = true)]
async fn keys_stay_quick_beside_many_small_files_that_close_at_once() {
    let way = slow();
    let mut pair = joined(&way).await;
    let idle = pair.typing().await;
    let (near, far) = pair.file().await;
    carry(&near, &far, WHOLE).await;
    let (_, none) = mpsc::unbounded_channel();
    let mut files = std::mem::replace(&mut pair.files, none);
    let life = pair.life.clone();
    pair.life.go("testTakes", async move {
        while let Some(far) = files.recv().await {
            life.go("testReads", async move {
                let mut chunk = vec![0; CHUNK];
                while let Ok(1..) = far.read(&mut chunk).await {}
            });
        }
    });
    for _ in 0..100 {
        let home = pair.home.clone();
        pair.life.go("testWrites", async move {
            while let Ok((channel, requests)) = home.open(home.ctx(), "file", b"").await {
                let near = home.bulk(home.ctx(), channel, requests);
                let _ = near.write(&[0; SMALL_FILE]).await;
            }
        });
    }
    let typing = pair.typing().await;
    let chunk = Duration::from_secs_f64(CHUNK as f64 / way.rate());
    let allowed = idle + Duration::from_millis(10) + chunk;
    println!("idle {idle:?}, beside small files {typing:?} of {allowed:?}");
    assert!(typing <= allowed);
    pair.end().await;
}

/// Something that nobody reads makes the way count as busy, but what went early before is not owed.
async fn an_answer_leaves_at_once_beside_a_reader_that_stopped(way: Way) {
    let mut pair = joined(&way).await;
    let (near, far) = pair.file().await;
    carry(&near, &far, WHOLE).await;
    let quick = took(carry(&near, &far, ANSWER)).await;
    near.write(&[0; 2 * CHUNK]).await.unwrap();
    tokio::time::sleep(Duration::from_secs(1)).await;
    read(&far, 2 * CHUNK).await;
    answers(&near, &far, 1000).await;

    let (still, _unread) = pair.file().await;
    still.write(&[0; ANSWER]).await.unwrap();
    tokio::time::sleep(Duration::from_millis(500)).await;
    let beside = took(carry(&near, &far, ANSWER)).await;
    println!("an answer {quick:?}, beside a stopped reader {beside:?}");
    assert!(beside <= quick * 2);
    pair.end().await;
}

#[tokio::test(start_paused = true)]
async fn an_answer_leaves_at_once_beside_a_reader_that_stopped_on_a_fast_way() {
    let way = Way::new(50e6, Duration::from_millis(1));
    an_answer_leaves_at_once_beside_a_reader_that_stopped(way).await;
}

#[tokio::test(start_paused = true)]
async fn an_answer_leaves_at_once_beside_a_reader_that_stopped_on_a_slow_way() {
    an_answer_leaves_at_once_beside_a_reader_that_stopped(slow()).await;
}

/// How long a typed key takes until its terminal shows it.
async fn echoed(pair: &Pair, echo: &mut Attached) -> Duration {
    let shown = async {
        tokio::join!(pair.key(), async {
            echo.events.recv().await.unwrap();
            echo.stream.acknowledge();
        });
    };
    took(shown).await
}

#[tokio::test(start_paused = true)]
async fn a_key_shows_quickly_beside_a_terminal_and_when_another_screen_catches_up() {
    let way = Way::new(10e6, Duration::from_micros(13_500));
    let mut pair = joined(&way).await;
    let (mut held, prints) = pair.terminal("held").await;
    let (mut echo, _) = pair.terminal("echo").await;
    prints.send(printed(vec![0; CHUNK])).await.unwrap();
    held.events.recv().await.unwrap();
    let idle = echoed(&pair, &mut echo).await;
    let arrived = loaded(&mut pair, Load::Terminal).await;

    let mut times = Vec::new();
    let began = Instant::now();
    for _ in 0..TYPED {
        tokio::time::sleep(TYPED_EVERY).await;
        times.push(echoed(&pair, &mut echo).await);
    }
    let used = arrived.load(Ordering::Relaxed) as f64 / began.elapsed().as_secs_f64() / way.rate();
    times.sort();
    held.stream.acknowledge();
    let caught_up = echoed(&pair, &mut echo).await;

    let allowed = Duration::from_millis(10) + Duration::from_secs_f64(CHUNK as f64 / way.rate());
    let typing = times[TYPED / 2];
    println!(
        "idle {idle:?}, loaded {typing:?}, caught up {caught_up:?}, {allowed:?} more at most, used {used:.3}"
    );
    assert!(typing <= idle + allowed);
    assert!(caught_up <= idle + allowed);
    assert!(used >= 0.9);
    pair.end().await;
}

/// The times of keys beside a terminal whose reader pauses after each event, the quickest first.
async fn keys_beside_a_slow_reader(way: &Way, pause: Duration) -> Vec<Duration> {
    let mut pair = joined(way).await;
    let (near, far) = pair.file().await;
    carry(&near, &far, WHOLE).await;
    let (mut echo, _) = pair.terminal("echo").await;
    let (mut slow, screen) = pair.terminal("slow").await;
    pair.life.go("testPrints", async move {
        let event = printed(vec![0; TERMINAL_EVENT]);
        while screen.send(event.clone()).await.is_ok() {}
    });
    pair.life.go("testReadsSlowly", async move {
        while slow.events.recv().await.is_some() {
            tokio::time::sleep(pause).await;
            slow.stream.acknowledge();
        }
    });
    let (began, mut times) = (Instant::now(), Vec::new());
    while began.elapsed() < WATCHED {
        tokio::time::sleep(TYPED_EVERY).await;
        times.push(echoed(&pair, &mut echo).await);
    }
    pair.end().await;
    times.sort();
    times
}

#[tokio::test(start_paused = true)]
async fn a_key_waits_no_longer_than_a_slow_reader_beside_it_pauses() {
    let pause = Duration::from_secs(3);
    let way = Way::new(50e6, Duration::from_millis(1));
    let times = keys_beside_a_slow_reader(&way, pause).await;
    let longest = times[times.len() - 1];
    println!("longest {longest:?}");
    assert!(longest <= pause);
}

#[tokio::test(start_paused = true)]
async fn keys_stay_quick_beside_a_slow_reader_on_a_weak_way() {
    let way = Way::new(0.5e6, Duration::from_millis(15));
    let times = keys_beside_a_slow_reader(&way, Duration::from_millis(100)).await;
    let typing = times[times.len() / 2];
    let chunk = Duration::from_secs_f64(CHUNK as f64 / way.rate());
    let allowed = way.one_way() * 2 + Duration::from_millis(10) + chunk;
    println!("weak way, loaded {typing:?} of {allowed:?}");
    assert!(typing <= allowed);
}
