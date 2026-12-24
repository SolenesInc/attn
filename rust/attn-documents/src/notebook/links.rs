use std::collections::HashSet;

/// The targets of the links that lead from the Notebook's root, each once.
pub fn links(body: &str) -> Vec<String> {
    let ends = |c: char| matches!(c, ')' | ' ' | '\t' | '\n' | '\r' | '\u{c}');
    let mut targets = Vec::new();
    let mut seen = HashSet::new();
    let mut at = 0;
    let mut end = 0;
    while let Some(link) = body[at..].find('[') {
        let Some(close) = body[at + link..].find(']') else {
            break;
        };
        at += link + close + 1;
        if !body[at..].starts_with("(/") {
            continue;
        }
        let from = at + 1;
        if end < from {
            let Some(length) = body[from..].find(ends) else {
                break;
            };
            end = from + length;
        }
        if end > from + 1 && body[end..].starts_with(')') {
            let target = &body[from..end];
            if seen.insert(target) {
                targets.push(target.to_owned());
            }
            at = end + 1;
        }
    }
    targets
}
