#![expect(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    reason = "test code exercises runtime and filesystem primitives directly"
)]
#![expect(clippy::unwrap_used, reason = "integration test helpers")]

use std::collections::{BTreeMap, HashMap};
use std::error::Error;
use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};

use attn_foundation::command::{self, Caller, Handler, HandlerError, Layer, Then};
use attn_foundation::http::Proxies;
use attn_foundation::launchcontract::{ApprovalRoute, PreparedLaunchAttempt, UnattendedLaunchSpec};
use attn_foundation::protocol::{self, CourierFrame, KittyImageFrame, RefusedError, RequestFrame};
use attn_foundation::setting::{self, Class};
use attn_foundation::who::{Actor, Address, MemberKey, Party};
use attn_foundation::{
    automode, colors, delegationprefs, embedfiles, filetypes, launchenv, machinename, modeltiers,
    rankkey, sessionref, shortid, statemarker, textdiff, unixsock,
};
use attn_rt::CancelCtx;
use attn_rt::files::here;
use attn_rt::golang;
use reqwest::Url;
use serde::Deserialize;
use serde_json::Value;

type Answers = BTreeMap<String, String>;

struct Go {
    values: BTreeMap<String, Answers>,
}

impl Go {
    fn read() -> Go {
        let values = include_str!("../testdata/values.json");
        Go {
            values: serde_json::from_str(values).unwrap(),
        }
    }

    fn agrees(&mut self, name: &str, answer: impl Fn(&str) -> String) {
        let questions = self
            .values
            .remove(name)
            .unwrap_or_else(|| panic!("Go prints no {name}"));
        for (question, want) in questions {
            assert_eq!(answer(&question), want, "{name} of {question:?}");
        }
    }
}

fn told<T: std::fmt::Display>(answer: Result<T, impl std::fmt::Display>) -> String {
    match answer {
        Ok(answer) => answer.to_string(),
        Err(err) => format!("error: {err}"),
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(text: &str) -> Vec<u8> {
    let digits = text.as_bytes().chunks(2);
    digits
        .map(|two| u8::from_str_radix(str::from_utf8(two).unwrap(), 16).unwrap())
        .collect()
}

fn two(question: &str) -> (&str, &str) {
    question.split_once('|').unwrap()
}

fn read<'a, T: Deserialize<'a>>(question: &'a str) -> T {
    serde_json::from_str(question).unwrap()
}

#[test]
fn the_foundations_answer_as_go_does() {
    let mut go = Go::read();
    files(&mut go);
    texts(&mut go);
    launches(&mut go);
    wire(&mut go);
    proxies(&mut go);
    people(&mut go);
    delegation(&mut go);
    commands(&mut go);
    settings(&mut go);
    let in_processes_rs = ["buildinfo.patched", "logging.truncated"];
    let asked = |name: &&String| !in_processes_rs.contains(&&name[..]);
    let left: Vec<_> = go.values.keys().filter(asked).collect();
    assert!(left.is_empty(), "nothing compares {left:?}");
}

fn files(go: &mut Go) {
    go.agrees("filetypes.of", filetypes::of);
    go.agrees("filetypes.media_type", |path| {
        filetypes::media_type(path).into()
    });
    go.agrees("filetypes.image_mime", |kind| {
        filetypes::image_mime(kind).unwrap_or_default().into()
    });
    go.agrees("filetypes.opens_in_system_app", |kind| {
        filetypes::opens_in_system_app(kind).to_string()
    });
    go.agrees("unixsock.socket_dirs", |dir| {
        unixsock::socket_dirs(dir).join(" ")
    });
}

fn texts(go: &mut Go) {
    go.agrees("sessionref.short", |id| sessionref::short(id).into());
    go.agrees("sessionref.id_prefix", sessionref::id_prefix);
    go.agrees("sessionref.key_of", |id| {
        let key = sessionref::key_of(id);
        format!("{} {}", key.unwrap_or_default(), key.is_some())
    });
    go.agrees("sessionref.names", |reference| {
        sessionref::names(reference, "64cf7d18-728e-41f7-afaa-ac3d8f7ff097").to_string()
    });
    go.agrees("statemarker.parse", |text| {
        told(statemarker::parse(text).map(Option::unwrap_or_default))
    });
    go.agrees("statemarker.strip", statemarker::strip);
    go.agrees("rankkey.between", |ends| {
        let (a, b) = two(ends);
        told(rankkey::between(a, b))
    });
    go.agrees("rankkey.seed", |count| {
        rankkey::seed(count.parse().unwrap()).join(" ")
    });
    go.agrees("rankkey.after", rankkey::after);
    go.agrees("textdiff.standing", |versions| {
        #[derive(Deserialize)]
        #[serde(rename_all = "PascalCase")]
        struct Version<'a> {
            text: std::borrow::Cow<'a, str>,
            #[serde(default)]
            own: bool,
        }
        let versions: Vec<Version> = read(versions);
        let versions: Vec<_> = versions
            .iter()
            .map(|version| textdiff::Version {
                text: &version.text,
                own: version.own,
            })
            .collect();
        golang::json(&textdiff::standing(&versions)).unwrap()
    });
    go.agrees("colors.check_scheme", |id| {
        told(colors::check_scheme(id).map(|()| "ok"))
    });
    go.agrees("colors.check_overrides", |value| {
        told(colors::check_overrides(value).map(|()| "ok"))
    });
}

fn launches(go: &mut Go) {
    go.agrees("launchcontract.attempt", |attempt| {
        golang::json(&read::<PreparedLaunchAttempt>(attempt)).unwrap()
    });
    let spec = |text: &str| read::<UnattendedLaunchSpec>(text);
    go.agrees("launchcontract.validate", |text| {
        told(spec(text).validate().map(|()| "ok"))
    });
    go.agrees("launchcontract.defaults", |text| {
        golang::json(&spec(text).with_legacy_defaults()).unwrap()
    });
    go.agrees("launchcontract.route", |text| {
        let modes = [(false, false), (false, true), (true, false), (true, true)];
        let routes = modes.map(|(yolo, auto)| ApprovalRoute::resolve(yolo, auto, &spec(text)));
        routes.map(ApprovalRoute::as_str).join(" ")
    });
    go.agrees("automode.convert_glob", |question| {
        let (glob, decision) = two(question);
        match automode::convert_glob(glob, decision, "because") {
            Some(rule) => golang::json(&rule).unwrap(),
            None => "none".into(),
        }
    });
    go.agrees("automode.strip_shipped", |patterns| {
        let rule = |pattern| automode::Rule {
            pattern,
            decision: "allow".into(),
            justification: String::new(),
        };
        let literals = |pattern: &str| rule(automode::tokens(pattern.split_whitespace()));
        let mut rules: Vec<_> = patterns.split(';').map(literals).collect();
        rules.push(rule(vec![automode::PatternToken {
            alternatives: vec!["a".into(), "b".into()],
        }]));
        golang::json(&automode::strip_shipped_rules(rules)).unwrap()
    });

    #[derive(Default, Deserialize)]
    #[serde(default)]
    struct Given {
        env: Vec<String>,
        own: Vec<String>,
        routing: Vec<String>,
        name: String,
        caller: String,
        attn: String,
    }
    go.agrees("launchenv.with_active_attn_first", |question| {
        let given: Given = read(question);
        launchenv::with_active_attn_first(&given.env, &given.attn).join("\n")
    });
    go.agrees("launchenv.agent", |question| {
        let given: Given = read(question);
        let agent = launchenv::Agent {
            name: given.name,
            caller: given.caller,
            attn: given.attn,
            own: given.own,
            routing: given.routing,
        };
        agent.env(&given.env).join("\n")
    });
    go.agrees("launchenv.lookup_path", |question| {
        launchenv::lookup(&read::<Given>(question).env, "PATH").into()
    });
}

#[derive(Debug)]
struct Outer<E>(E);

impl<E: std::fmt::Display> std::fmt::Display for Outer<E> {
    fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(to, "outer: {}", self.0)
    }
}

impl<E: Error + 'static> Error for Outer<E> {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        Some(&self.0)
    }
}

fn wire(go: &mut Go) {
    go.agrees("protocol.pr_id", |id| {
        told(protocol::PrId::parse(id).map(|pr| {
            let written = protocol::format_pr_id(&pr.host, &pr.repo, pr.number);
            format!("{} {} {} {written}", pr.host, pr.repo, pr.number)
        }))
    });
    go.agrees("protocol.parse_duration", |text| {
        told(protocol::parse_duration(text))
    });
    go.agrees(
        "protocol.timestamp",
        |text| match protocol::timestamp_time(text) {
            Some(at) => format!("false {}", protocol::timestamp(at)),
            None => "true".into(),
        },
    );
    go.agrees("protocol.chat_sign_in_running", |phase| {
        protocol::chat_sign_in_running(phase).to_string()
    });
    go.agrees("protocol.heat", |name| {
        golang::duration_string(match name {
            "hot" => protocol::HEAT_HOT_DURATION,
            "warm" => protocol::HEAT_WARM_DURATION,
            "hot interval" => protocol::HEAT_HOT_INTERVAL,
            "warm interval" => protocol::HEAT_WARM_INTERVAL,
            _ => protocol::HEAT_COLD_INTERVAL,
        })
    });
    go.agrees("protocol.cli_text", |text| protocol::cli_text(text).into());
    go.agrees("protocol.mentioned_text", |text| {
        let limit = attn_protocol::go_values::REFUSAL_LIMIT;
        let outer = Outer(RefusedError::new(limit, text));
        let plain: Box<dyn Error> = text.into();
        format!(
            "{outer}|{}|{}|{}",
            protocol::mentioned_text(&outer),
            protocol::refusal_of(&outer).unwrap(),
            protocol::mentioned_text(&*plain)
        )
    });
    go.agrees("protocol.delegate", |frame| {
        let delegate = serde_json::from_str::<protocol::Delegate>(frame);
        told(delegate.map(|protocol::Delegate(message)| golang::json(&message.assignment).unwrap()))
    });
    go.agrees("protocol.encode", |name| {
        let long = "x".repeat(256);
        let kitty = |format, generation, pixels| KittyImageFrame {
            terminal_id: "t".into(),
            image_id: 7,
            generation,
            width: 2,
            height: 3,
            format,
            pixels,
        };
        let courier = |courier: &str, n, fresh, load| CourierFrame {
            courier: courier.into(),
            n,
            fresh,
            load,
        };
        let request = |id: &str, body| RequestFrame {
            request_id: id.into(),
            body,
        };
        let pty = protocol::encode_pty_output_frame;
        let frame = match name {
            "pty" => pty("t-é", 0x0102_0304, b"ab"),
            "pty empty" => pty("t", 1, b""),
            "pty no id" => pty("", 1, b""),
            "pty long" => pty(&long, 1, b""),
            "kitty" => kitty(1, 1 << 40, &[9]).encode(),
            "kitty bare" => kitty(1, 1, &[]).encode(),
            "kitty odd" => kitty(4, 1, &[9]).encode(),
            "courier" => courier("c-1", 9, true, b"x").encode(),
            "courier no id" => courier("", 0, false, b"").encode(),
            "chunk" => request("r", b"xy").encode(protocol::FRAME_FILE_CHUNK),
            "rows" => request("", b"[]").encode(protocol::FRAME_CHAT_ROWS),
            "rows long" => request(&long, b"").encode(protocol::FRAME_CHAT_ROWS),
            _ => panic!("nothing encodes {name}"),
        };
        told(frame.map(|frame| hex(&frame)))
    });
    go.agrees("protocol.decode", |frame| {
        let frame = unhex(frame);
        let request = |kind| {
            let read = RequestFrame::decode(kind, &frame);
            told(read.map(|f| format!("{} {}", f.request_id, hex(f.body))))
        };
        let pty = protocol::decode_pty_output_frame(&frame);
        let kitty = KittyImageFrame::decode(&frame);
        let courier = CourierFrame::decode(&frame);
        [
            told(pty.map(|f| format!("{} {} {}", f.terminal_id, f.seq, hex(f.data)))),
            told(kitty.map(|f| {
                let size = format!("{} {}", f.width, f.height);
                let image = format!("{} {} {}", f.terminal_id, f.image_id, f.generation);
                format!("{image} {size} {} {}", f.format, hex(f.pixels))
            })),
            told(courier.map(|f| format!("{} {} {} {}", f.courier, f.n, f.fresh, hex(f.load)))),
            request(protocol::FRAME_FILE_CHUNK),
            request(protocol::FRAME_CHAT_ROWS),
        ]
        .join("|")
    });
}

fn people(go: &mut Go) {
    go.agrees("who.party", |text| told(Party::parse(text)));
    go.agrees("who.actor", |text| told(Actor::parse(text)));
    go.agrees("who.address", |text| told(Address::parse(text)));
    go.agrees("who.stored_session", |id| {
        let stored = serde_json::to_value(Party::session(id));
        told(stored.map(|text| text.as_str().unwrap().to_string()))
    });
}

fn settings(go: &mut Go) {
    let class = |class| match class {
        Class::Home => 1,
        Class::Machine => 2,
    };
    go.agrees("setting.lookup", |key| match setting::lookup(key) {
        Some(s) => format!(
            "{s} {} {} {} {} {}",
            class(s.class),
            s.is_family(),
            s.read_only(),
            s.shown("value"),
            s.with_default(" ")
        ),
        None => format!("none {}", class(setting::class_of(key))),
    });
    go.agrees("setting.refusal", |key| {
        let feature = setting::lookup(key).unwrap();
        let timing = feature.info.applies.unwrap().timing();
        format!("{}|{timing}", feature.refusal())
    });
    go.agrees("setting.parse_bool", |value| {
        setting::parse_bool(value).to_string()
    });
    let price = setting::SESSION_COST_PRICE.named("gpt-6");
    assert_eq!(price.key, "session_cost.price.gpt-6");
}

fn delegation(go: &mut Go) {
    let overrides = modeltiers::parse_overrides(
        r#"[{"harness":"pi","model":"gpt-6-luna","tier":"deep"},{"harness":"pi","model":"default","tier":"deep"},{"harness":"pi","model":"gemini-3-flash","tier":"light"},{"harness":"pi","kind":"chat","model":"opus","tier":"light"}]"#,
    );
    let overrides = overrides.unwrap();
    go.agrees("modeltiers.assign", |question| {
        let (harness, rest) = two(question);
        let (model, tier_name) = two(rest);
        let key = modeltiers::Key {
            harness: harness.into(),
            kind: "terminal".into(),
            model: model.into(),
        };
        let assigned = modeltiers::assign(&overrides, &key, tier_name);
        format!("{} {} {}", assigned.tier, assigned.source, assigned.shipped)
    });
    go.agrees("modeltiers.parse_overrides", |raw| {
        told(modeltiers::parse_overrides(raw).map(|overrides| {
            let lines = overrides.into_iter();
            let line = |(key, tier): (modeltiers::Key, &str)| {
                format!("{} {} {} {tier}", key.harness, key.kind, key.model)
            };
            let mut lines: Vec<_> = lines.map(line).collect();
            lines.sort();
            lines.join("\n")
        }))
    });
    let config = |text: &str| read::<attn_protocol::DelegationPreferences>(text);
    go.agrees("delegationprefs.validate", |text| {
        told(delegationprefs::validate(&config(text)).map(|()| "ok"))
    });
    go.agrees("delegationprefs.active", |text| {
        golang::json(&delegationprefs::active(&config(text))).unwrap()
    });
    go.agrees("delegationprefs.resolve", |question| {
        #[derive(Default, Deserialize)]
        #[serde(default, rename_all = "PascalCase")]
        struct Request {
            role: String,
            choice: String,
            fallback: bool,
            revision: Option<i64>,
            harness: Option<String>,
            kind: Option<String>,
            model: Option<String>,
            effort: Option<String>,
        }
        let (asked, text) = two(question);
        let asked: Request = read(asked);
        let asked = delegationprefs::Request {
            role: asked.role,
            choice: asked.choice,
            fallback: asked.fallback,
            revision: asked.revision,
            harness: asked.harness,
            kind: asked.kind.map(attn_protocol::SessionKind::from_wire),
            model: asked.model,
            effort: asked.effort,
        };
        let resolved = delegationprefs::resolve(&config(text), &asked);
        told(resolved.map(|resolved| golang::json(&resolved).unwrap()))
    });
    go.agrees("delegationprefs.changes", |question| {
        let (before, after) = two(question);
        delegationprefs::changes(&config(before), &config(after)).join("\n")
    });
}

fn wait<T>(work: impl Future<Output = T>) -> T {
    let runtime = tokio::runtime::Builder::new_current_thread().build();
    runtime.unwrap().block_on(work)
}

fn answering(answer: impl Fn() -> Result<Then, HandlerError> + Send + Sync + 'static) -> Handler {
    command::typed_legacy(move |_, _, _: Value| std::future::ready(answer()))
}

fn layer_of(agent_msg: &Handler) -> Layer {
    let plain = answering(|| Err("plain".into()));
    let mut handlers = HashMap::new();
    let Err(missing) = Layer::new(HashMap::new()) else {
        panic!("a layer without handlers is made");
    };
    let missing = missing.strip_prefix("command layer: ").unwrap();
    for problem in missing.split("; ") {
        let name: String = read(problem.strip_prefix("no handler for ").unwrap());
        handlers.insert(&*name.leak(), plain.clone());
    }
    handlers.insert("agent msg", agent_msg.clone());
    Layer::new(handlers).unwrap_or_else(|err| panic!("{err}"))
}

fn commands(go: &mut Go) {
    let plain = answering(|| Err("plain".into()));
    go.agrees("command.without_daemon", |_| {
        let handlers = HashMap::from([("nope", plain.clone()), ("agent msg", plain.clone())]);
        told(Layer::without_daemon(handlers).map(|_| "ok"))
    });
    let layer = layer_of(&plain);
    go.agrees("command.callers", |name| {
        let mut told = vec![
            command::caller_role(name).to_string(),
            command::session_flag_names_target(name).to_string(),
        ];
        for profile in ["", "p"] {
            let caller = Caller {
                terminal: "t-1".into(),
                profile: profile.into(),
                ..Caller::default()
            };
            let ran = wait(layer.run(CancelCtx::background(), caller, name, ""));
            let refusal = ran.err().unwrap();
            told.extend([refusal.code, refusal.message, refusal.fix]);
        }
        for profile in ["", "p"] {
            let caller = Caller {
                client: Some(command::Client {
                    id: "c-1".into(),
                    ..Default::default()
                }),
                profile: profile.into(),
                ..Caller::default()
            };
            let ran = wait(layer.run(CancelCtx::background(), caller, name, ""));
            let refusal = ran.err().unwrap();
            told.extend([refusal.code, refusal.message, refusal.fix]);
        }
        told.join("|")
    });
    go.agrees("command.response", |kind| {
        let kind = kind.to_string();
        let layer = layer_of(&answering(move || {
            let limit = attn_protocol::go_values::REFUSAL_CONFLICT;
            Err(match &kind[..] {
                "plain" => "plain".into(),
                "usage" => Outer(command::usage("pass {attn ask}")).into(),
                "fixed" => Outer(command::refuse(command::CODE_NO_SENDER, "no sender")).into(),
                "has fix" => command::Refusal {
                    code: command::CODE_NO_SENDER.into(),
                    message: "m".into(),
                    fix: "own".into(),
                    arguments: false,
                }
                .into(),
                "refused" => Outer(RefusedError::new(limit, "see {attn ask}")).into(),
                _ => return Then::answer(&BTreeMap::from([("a", "<b>")])),
            })
        }));
        let caller = Caller::default();
        let ran = wait(layer.run(CancelCtx::background(), caller, "agent msg", ""));
        golang::json(&command::Reply::of(ran).0).unwrap()
    });
    go.agrees("command.typed", |raw| {
        let handler = command::typed_legacy(|_, _, args: command::BotSetArgs| async move {
            let set = |text: Option<String>| text.unwrap_or("unset".into());
            let (description, instructions) = (set(args.description), set(args.instructions));
            let told = format!("{} {description} {instructions} {}", args.bot, args.model);
            Then::answer(&told)
        });
        let ran = wait(handler(CancelCtx::background(), Caller::default(), raw));
        told(ran.map(|then| then.text().unwrap()))
    });
    go.agrees("command.json_argument", |raw| {
        let handler = command::typed_legacy(|_, _, args: command::AutomationRunArgs| async move {
            let input = args.input.map(|input| input.get().to_string());
            Then::answer(&input.unwrap_or_default())
        });
        let ran = wait(handler(CancelCtx::background(), Caller::default(), raw));
        told(ran.map(|then| then.text().unwrap()))
    });
}

#[test]
fn a_machine_is_named_as_the_launcher_names_it() {
    #[derive(Deserialize)]
    struct Corpus {
        machines: Vec<Machine>,
        names: Vec<Case>,
        addresses: Vec<Case>,
    }
    #[derive(Deserialize)]
    struct Machine {
        id: String,
        name: String,
        #[serde(default)]
        home: bool,
    }
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Case {
        text: String,
        machine: Option<String>,
        rest: Option<String>,
        shared: Option<Vec<String>>,
        #[serde(default)]
        unknown: bool,
        #[serde(default)]
        plain: bool,
    }
    let corpus: Corpus = read(include_str!(
        "../../../internal/machinename/testdata/names.json"
    ));
    let machines: Vec<_> = corpus
        .machines
        .into_iter()
        .map(|m| machinename::Machine {
            id: m.id,
            name: m.name,
            home: m.home,
        })
        .collect();
    let refused_as_said = |case: &Case, err: &machinename::NameError| match err {
        machinename::NameError::Unknown { .. } => case.unknown,
        machinename::NameError::Shared { ids, .. } => case.shared.as_ref() == Some(ids),
    };
    for case in corpus.names {
        match machinename::read(&case.text, &machines) {
            Ok(machine) => assert_eq!(Some(machine.id), case.machine, "{}", case.text),
            Err(err) => assert!(refused_as_said(&case, &err), "{}: {err}", case.text),
        }
    }
    for case in corpus.addresses {
        match machinename::read_path(&case.text, &machines) {
            Ok(None) => assert!(case.plain, "{}", case.text),
            Ok(Some(path)) => {
                let read = (Some(path.machine.id), Some(path.rest));
                assert_eq!(read, (case.machine, case.rest), "{}", case.text);
            }
            Err(err) => assert!(refused_as_said(&case, &err), "{}: {err}", case.text),
        }
    }
}

#[test]
fn a_reference_is_kept_in_a_database_as_go_keeps_it() {
    let db = rusqlite::Connection::open_in_memory().unwrap();
    let kept =
        |who: &dyn rusqlite::ToSql| db.query_row("SELECT ?1", [who], |row| row.get::<_, String>(0));
    let chief = Party::member(MemberKey::parse("chief").unwrap());
    assert_eq!(kept(&chief).as_deref(), Ok("member:chief"));
    assert!(kept(&Party::session("")).is_err());
    assert!(kept(&Party::session("a b")).is_err());
    let read = |sql: &str| db.query_row(sql, [], |row| row.get::<_, Option<Party>>(0));
    assert_eq!(read("SELECT 'member:chief'").unwrap(), Some(chief.clone()));
    assert_eq!(
        read("SELECT CAST('member:chief' AS BLOB)").unwrap(),
        Some(chief)
    );
    assert_eq!(read("SELECT NULL").unwrap(), None);
    assert!(read("SELECT 'user'").is_err());
    assert!(read("SELECT 5").is_err());
}

#[test]
fn ids_are_short_and_differ() {
    let ids: std::collections::HashSet<_> = (0..1000).map(|_| shortid::new("s-")).collect();
    assert!(ids.len() > 990);
    for id in ids {
        let body = id.strip_prefix("s-").unwrap();
        let alphabet = attn_protocol::go_values::ID_ALPHABET;
        assert!(
            body.len() == 6 && body.chars().all(|c| alphabet.contains(c)),
            "{id}"
        );
    }
}

#[test]
fn a_file_is_installed_whole_and_left_alone_while_it_is_the_same() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_str().unwrap();
    let install = |content: &[u8]| {
        let files = [("deep/er/tool.sh", content)];
        here(|fs| embedfiles::install(fs, root, &files, 0o755))
    };
    install(b"one").unwrap();
    let path = dir.path().join("deep/er/tool.sh");
    let mode = || fs::metadata(&path).unwrap().permissions().mode() & 0o777;
    assert_eq!((fs::read(&path).unwrap(), mode()), (b"one".to_vec(), 0o755));
    fs::set_permissions(&path, PermissionsExt::from_mode(0o700)).unwrap();
    install(b"one").unwrap();
    assert_eq!(mode(), 0o700);
    install(b"two").unwrap();
    assert_eq!((fs::read(&path).unwrap(), mode()), (b"two".to_vec(), 0o755));
    assert_eq!(fs::read_dir(path.parent().unwrap()).unwrap().count(), 1);
    fs::remove_file(&path).unwrap();
    fs::create_dir(&path).unwrap();
    let refused = install(b"three").unwrap_err();
    assert!(
        refused.starts_with("rename ") && refused.ends_with("file exists"),
        "{refused}"
    );
    assert_eq!(fs::read_dir(path.parent().unwrap()).unwrap().count(), 1);
}

#[test]
fn a_socket_folder_is_this_users_and_a_new_listener_replaces_the_last() {
    use std::io::ErrorKind;
    use std::os::unix::net::UnixStream;

    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("sockets");
    let name = folder.to_str().unwrap();
    here(|fs| unixsock::ensure_private_dir(fs, name)).unwrap();
    fs::set_permissions(&folder, PermissionsExt::from_mode(0o755)).unwrap();
    here(|fs| unixsock::ensure_private_dir(fs, name)).unwrap();
    assert_eq!(
        fs::metadata(&folder).unwrap().permissions().mode() & 0o777,
        0o700
    );
    let link = dir.path().join("link");
    symlink(&folder, &link).unwrap();
    let refused = here(|fs| unixsock::ensure_private_dir(fs, link.to_str().unwrap())).unwrap_err();
    assert!(
        refused.ends_with("is not a directory of this user"),
        "{refused}"
    );

    let socket = folder.join("s");
    let listen = || here(|fs| unixsock::listen_atomically(fs, socket.to_str().unwrap()));
    let first = listen().unwrap();
    let second = listen().unwrap();
    let _caller = UnixStream::connect(&socket).unwrap();
    assert!(second.accept().is_ok());
    assert_eq!(first.accept().unwrap_err().kind(), ErrorKind::WouldBlock);
    assert_eq!(fs::read_dir(&folder).unwrap().count(), 1);
}

fn proxies(go: &mut Go) {
    go.agrees("http.proxies", |question| {
        let asked: Vec<_> = question.split('|').collect();
        let proxies = Proxies::new(asked[0], asked[1], asked[2]);
        let Some(proxy) = proxies.proxy_of(&Url::parse(asked[3]).unwrap()) else {
            return "none".into();
        };
        let host = format!("{}:{}", proxy.host_str().unwrap(), proxy.port().unwrap());
        let password = proxy.password().unwrap_or_default().replace("%40", "@");
        [proxy.scheme(), &host, proxy.username(), &password].join(" ")
    });
}
