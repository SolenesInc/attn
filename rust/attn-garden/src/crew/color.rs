use attn_rt::golang::text::to_lower;

/// The names of SVG 1.1, sorted.
const NAMES: [&str; 147] = [
    "aliceblue",
    "antiquewhite",
    "aqua",
    "aquamarine",
    "azure",
    "beige",
    "bisque",
    "black",
    "blanchedalmond",
    "blue",
    "blueviolet",
    "brown",
    "burlywood",
    "cadetblue",
    "chartreuse",
    "chocolate",
    "coral",
    "cornflowerblue",
    "cornsilk",
    "crimson",
    "cyan",
    "darkblue",
    "darkcyan",
    "darkgoldenrod",
    "darkgray",
    "darkgreen",
    "darkgrey",
    "darkkhaki",
    "darkmagenta",
    "darkolivegreen",
    "darkorange",
    "darkorchid",
    "darkred",
    "darksalmon",
    "darkseagreen",
    "darkslateblue",
    "darkslategray",
    "darkslategrey",
    "darkturquoise",
    "darkviolet",
    "deeppink",
    "deepskyblue",
    "dimgray",
    "dimgrey",
    "dodgerblue",
    "firebrick",
    "floralwhite",
    "forestgreen",
    "fuchsia",
    "gainsboro",
    "ghostwhite",
    "gold",
    "goldenrod",
    "gray",
    "green",
    "greenyellow",
    "grey",
    "honeydew",
    "hotpink",
    "indianred",
    "indigo",
    "ivory",
    "khaki",
    "lavender",
    "lavenderblush",
    "lawngreen",
    "lemonchiffon",
    "lightblue",
    "lightcoral",
    "lightcyan",
    "lightgoldenrodyellow",
    "lightgray",
    "lightgreen",
    "lightgrey",
    "lightpink",
    "lightsalmon",
    "lightseagreen",
    "lightskyblue",
    "lightslategray",
    "lightslategrey",
    "lightsteelblue",
    "lightyellow",
    "lime",
    "limegreen",
    "linen",
    "magenta",
    "maroon",
    "mediumaquamarine",
    "mediumblue",
    "mediumorchid",
    "mediumpurple",
    "mediumseagreen",
    "mediumslateblue",
    "mediumspringgreen",
    "mediumturquoise",
    "mediumvioletred",
    "midnightblue",
    "mintcream",
    "mistyrose",
    "moccasin",
    "navajowhite",
    "navy",
    "oldlace",
    "olive",
    "olivedrab",
    "orange",
    "orangered",
    "orchid",
    "palegoldenrod",
    "palegreen",
    "paleturquoise",
    "palevioletred",
    "papayawhip",
    "peachpuff",
    "peru",
    "pink",
    "plum",
    "powderblue",
    "purple",
    "red",
    "rosybrown",
    "royalblue",
    "saddlebrown",
    "salmon",
    "sandybrown",
    "seagreen",
    "seashell",
    "sienna",
    "silver",
    "skyblue",
    "slateblue",
    "slategray",
    "slategrey",
    "snow",
    "springgreen",
    "steelblue",
    "tan",
    "teal",
    "thistle",
    "tomato",
    "turquoise",
    "violet",
    "wheat",
    "white",
    "whitesmoke",
    "yellow",
    "yellowgreen",
];

/// Whether Go's renderer reads a colour, which decides what a sanitized icon keeps.
pub fn is_color(text: &str) -> bool {
    let text = to_lower(text);
    let text = &text[..];
    if text == "none" || text.is_empty() || NAMES.binary_search(&text).is_ok() {
        return true;
    }
    if let Some(digits) = text.strip_prefix('#') {
        return matches!(digits.len(), 3 | 6) && digits.bytes().all(|b| b.is_ascii_hexdigit());
    }
    let parts = |list: &str| -> Vec<String> {
        let list = list.strip_suffix(')').unwrap_or(list);
        list.split(',').map(|part| part.trim().into()).collect()
    };
    if let Some(list) = text.strip_prefix("rgba(") {
        let parts = parts(list);
        return parts.len() == 4
            && parts[..3].iter().all(|part| is_channel(part))
            && is_number(percentage(&parts[3]).unwrap_or(&parts[3]));
    }
    if let Some(list) = text.strip_prefix("rgb(") {
        let parts = parts(list);
        return parts.len() == 3 && parts.iter().all(|part| is_channel(part));
    }
    if let Some(list) = text.strip_prefix("hsl(") {
        let parts = parts(list);
        return parts.len() == 3
            && parts[0].parse::<i64>().is_ok()
            && parts[1..]
                .iter()
                .all(|part| is_number(part.strip_suffix('%').unwrap_or(part)));
    }
    false
}

fn percentage(text: &str) -> Option<&str> {
    text.strip_suffix('%').map(str::trim)
}

fn is_number(text: &str) -> bool {
    text.parse::<f64>().is_ok()
}

fn is_channel(text: &str) -> bool {
    match percentage(text) {
        Some(number) => is_number(number),
        None => text.parse::<i64>().is_ok(),
    }
}
