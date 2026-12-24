//! What surfaces answer, against what Go answered (`internal/rustvalues`).

use attn_markdown::json::{Value, serde_json};
use attn_modules::modules::Change;
use attn_modules::surface::catalog::{self, Prop};
use attn_modules::surface::{self, Surface};

fn go() -> Value {
    Value::parse(include_str!("../testdata/surface.json")).unwrap()
}

fn list(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

fn text(value: &Value) -> &str {
    value
        .as_str()
        .unwrap_or_else(|| panic!("not text: {value}"))
}

fn member<'a>(value: &'a Value, name: &str) -> &'a Value {
    value.get(name).unwrap_or(&Value::Null)
}

fn written(value: impl serde::Serialize) -> Value {
    Value::from(serde_json::to_value(value).unwrap())
}

fn array(items: impl IntoIterator<Item = Value>) -> Value {
    Value::Array(items.into_iter().collect())
}

fn changes(changes: &[Change]) -> Vec<Value> {
    changes
        .iter()
        .map(|change| {
            let path = written(&change.path);
            array([path].into_iter().chain(change.value.clone()))
        })
        .collect()
}

#[test]
fn the_catalog_is_gos() {
    let go = go();
    let want = member(&go, "catalog");
    let props = |props: &[Prop]| {
        array(props.iter().map(|prop| {
            array([
                written(prop.name),
                written(format!("{:?}", prop.kind)),
                written(prop.required),
                written(prop.choices),
                written(prop.doc),
            ])
        }))
    };
    let kinds = array(catalog::KINDS.iter().map(|kind| {
        let events = kind.events.iter();
        array([
            written(kind.name),
            written(kind.summary),
            written(kind.children),
            props(kind.props),
            array(events.map(|event| written([event.name, event.fields, event.doc]))),
            written(kind.plain),
            written(kind.rune),
        ])
    }));
    for (name, got) in [
        ("version", written(catalog::VERSION)),
        ("tones", written(catalog::TONES)),
        ("gaps", written(catalog::GAPS)),
        ("common", props(catalog::COMMON)),
        ("keyFields", written(catalog::KEY_FIELDS)),
        ("dropFields", written(catalog::DROP_FIELDS)),
        ("kinds", kinds),
        ("names", written(surface::KINDS)),
        ("maxDepth", written(surface::MAX_DEPTH)),
    ] {
        assert_eq!(&got, member(want, name), "{name}");
    }
    let names: Vec<&str> = catalog::KINDS.iter().map(|kind| kind.name).collect();
    assert_eq!(names, surface::KINDS);
    assert_eq!(member(want, "guideEndsWithReference").as_bool(), Some(true));
    let guide = include_str!("../../../internal/surface/guide.md");
    assert_eq!(
        surface::guide(),
        format!("{guide}\n{}", surface::reference())
    );
}

#[test]
fn frames_refuse_and_change_what_they_do_in_go() {
    let go = go();
    let sequences = list(member(&go, "sequences"));
    assert!(sequences.len() > 250);
    for (number, sequence) in sequences.iter().enumerate() {
        let stored = Value::parse(text(member(sequence, "stored"))).unwrap();
        let mut s = Surface::load(Some(&stored));
        for (at, step) in list(member(sequence, "steps")).iter().enumerate() {
            let which = format!("sequence {number}, step {at}: {step}\nstored {stored}");
            let mut resolved = false;
            if let Some(frame) = step.get("replace") {
                let refused = s.replace(text(frame).as_bytes());
                assert_eq!(&written(refused), member(step, "refused"), "{which}");
            } else if let Some(base) = step.get("resolve") {
                resolved = true;
                s.resolve_media(text(base));
            } else {
                let mut refused = Vec::new();
                for (i, op) in list(member(step, "apply")).iter().enumerate() {
                    for mut one in s.apply(&[text(op)]) {
                        one.op = Some(i);
                        refused.push(one);
                    }
                }
                assert_eq!(&written(refused), member(step, "refused"), "{which}");
            }
            let mut changed = changes(&s.changes("data"));
            if resolved {
                changed.sort_by_key(Value::to_string);
            }
            assert_eq!(&array(changed), member(step, "changes"), "{which}");
            assert_eq!(surface::plain(&s), text(member(step, "plain")), "{which}");
            if step.get("commit").is_some() {
                s.commit();
            }
        }
        let snapshot = Value::Object(s.snapshot());
        assert_eq!(&snapshot, member(sequence, "snapshot"), "sequence {number}");
        assert_eq!(
            &written(s.count()),
            member(sequence, "count"),
            "sequence {number}"
        );
    }
}

fn unhex(text: &str) -> Vec<u8> {
    let digits = text.as_bytes().chunks(2);
    digits
        .map(|two| u8::from_str_radix(str::from_utf8(two).unwrap(), 16).unwrap())
        .collect()
}

#[test]
fn input_is_read_and_refused_as_go_reads_it() {
    let go = go();
    let inputs = list(member(&go, "inputs"));
    assert!(inputs.len() > 750);
    for case in inputs {
        let input = match case.get("hex") {
            Some(hex) => unhex(text(hex)),
            None => text(member(case, "text")).as_bytes().to_vec(),
        };
        let shown = String::from_utf8_lossy(&input).into_owned();
        let (frames, title) = match surface::parse_input(&input) {
            Ok(read) => read,
            Err(err) => {
                assert_eq!(Some(err.as_str()), case.get("error").map(text), "{shown:?}");
                continue;
            }
        };
        assert_eq!(case.get("error"), None, "{shown:?} was read");
        let raw = |raw: &Vec<u8>| written(String::from_utf8_lossy(raw));
        let read = array(frames.iter().map(|frame| {
            array([
                written(frame.hello),
                written(&frame.app),
                written(&frame.surface),
                written(&frame.title),
                frame.nodes.as_ref().map_or(Value::Null, raw),
                frame
                    .ops
                    .as_ref()
                    .map_or(Value::Null, |ops| array(ops.iter().map(raw))),
            ])
        }));
        assert_eq!(&read, member(case, "frames"), "{shown:?}");
        assert_eq!(title, text(member(case, "title")), "{shown:?}");
        let mut s = Surface::load(None);
        let refused = surface::apply_frames(&mut s, &frames);
        assert_eq!(&written(refused), member(case, "refused"), "{shown:?}");
        assert_eq!(surface::plain(&s), text(member(case, "plain")), "{shown:?}");
    }
}

#[test]
fn positions_are_the_ones_go_gives() {
    let go = go();
    let betweens = list(member(&go, "between"));
    assert!(betweens.len() > 3000);
    for case in betweens {
        let case_of = list(case);
        let (a, b) = (text(&case_of[0]), text(&case_of[1]));
        let want = match case_of[2].as_str() {
            Some(position) => Ok(position.to_string()),
            None => Err(text(&case_of[3]).to_string()),
        };
        assert_eq!(surface::between(a, b), want, "between {a:?} and {b:?}");
    }
    for case in list(member(&go, "spread")) {
        let case_of = list(case);
        let (a, b) = (text(&case_of[0]), text(&case_of[1]));
        let n = case_of[2].as_i64().unwrap() as usize;
        let want = match case_of[3].as_array() {
            Some(positions) => Ok(positions.iter().map(|p| text(p).to_string()).collect()),
            None => Err(text(&case_of[4]).to_string()),
        };
        assert_eq!(
            surface::spread(a, b, n),
            want,
            "{n} between {a:?} and {b:?}"
        );
    }
}
