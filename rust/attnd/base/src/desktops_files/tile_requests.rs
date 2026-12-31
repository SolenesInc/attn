use attn_foundation::command::{CODE_UNKNOWN_KEY, Refusal, TilePressArgs, refuse, usage};
use attn_protocol::{TileDrag, TilePoint, TileRequestMessage};
use attn_rt::golang::quote;

const KEY_NAMES: &[&str] = &[
    "Up",
    "Down",
    "Left",
    "Right",
    "Enter",
    "Escape",
    "Home",
    "End",
    "PageUp",
    "PageDown",
    "Backspace",
    "Delete",
    "Space",
];

pub fn tile_press_request(args: TilePressArgs) -> Result<TileRequestMessage, Refusal> {
    let mut request = TileRequestMessage {
        action: attn_protocol::TileAction::Press,
        ..TileRequestMessage::default()
    };
    if !args.keys.is_empty() {
        let keys = args.keys.iter().map(|raw| {
            tile_key(raw).ok_or_else(|| {
                let (raw, names) = (quote(raw), KEY_NAMES.join(", "));
                refuse(CODE_UNKNOWN_KEY, format!("unknown key {raw}; keys are {names}, or one character, each with an optional Shift+"))
            })
        });
        request.keys = Some(keys.collect::<Result<_, _>>()?);
    } else if !args.at.is_empty() {
        request.at = Some(tile_point("at", &args.at)?);
    } else if !args.hover.is_empty() {
        request.hover = Some(tile_point("hover", &args.hover)?);
    } else {
        match (args.from.is_empty(), args.to.is_empty()) {
            (false, false) => {
                request.drag = Some(TileDrag {
                    from: tile_point("from", &args.from)?,
                    to: tile_point("to", &args.to)?,
                });
            }
            (true, true) => {
                return Err(usage("pass {keys}, {at}, {hover}, or {from} and {to}"));
            }
            _ => return Err(usage("a drag needs both {from} and {to}")),
        }
    }
    Ok(request)
}

fn tile_key(raw: &str) -> Option<String> {
    let (shift, name) = match raw.split_once('+') {
        Some((prefix, rest)) if prefix.eq_ignore_ascii_case("shift") && !rest.is_empty() => {
            ("Shift+", rest)
        }
        _ => ("", raw),
    };
    if name.chars().count() == 1 {
        return Some(format!("{shift}{name}"));
    }
    let known = KEY_NAMES
        .iter()
        .find(|known| known.eq_ignore_ascii_case(name))?;
    Some(format!("{shift}{known}"))
}

fn tile_point(arg: &str, raw: &str) -> Result<TilePoint, Refusal> {
    let point = raw.split_once(',').and_then(|(x, y)| {
        let (x, y): (f64, f64) = (x.trim().parse().ok()?, y.trim().parse().ok()?);
        (x.is_finite() && y.is_finite()).then_some(TilePoint { x, y })
    });
    point.ok_or_else(|| {
        let raw = quote(raw);
        usage(format!(
            "{{{arg}}} {raw} is not a point; write it as x,y, such as 120,80"
        ))
    })
}
