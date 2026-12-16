pub(crate) fn is_path(query: &str) -> bool {
    let q = query.trim_start();
    q.starts_with('/')
        || q.starts_with('~')
        || q == "."
        || q.starts_with("./")
        || q.starts_with("../")
}

pub(crate) fn browse_input(query: &str, root: Option<&str>) -> Option<String> {
    let q = query.trim_start();
    if !is_path(q) {
        return None;
    }
    if q.starts_with('/') || q.starts_with('~') {
        return Some(q.to_owned());
    }
    Some(normalized(&format!("{}/{q}", root?)))
}

fn normalized(path: &str) -> String {
    let trailing = path.ends_with('/');
    let absolute = path.starts_with('/');
    let mut steps: Vec<&str> = Vec::new();
    for segment in path.split('/') {
        match segment {
            "" | "." => {}
            ".." if steps.last().is_some_and(|s| *s != "..") => {
                steps.pop();
            }
            ".." if absolute => {}
            segment => steps.push(segment),
        }
    }
    let joined = format!("{}{}", if absolute { "/" } else { "" }, steps.join("/"));
    match joined.as_str() {
        "/" | "" => {
            if absolute {
                "/".into()
            } else {
                ".".into()
            }
        }
        _ if trailing => format!("{joined}/"),
        _ => joined,
    }
}

pub(crate) fn descend(shown: &str) -> String {
    if shown.ends_with('/') {
        shown.to_owned()
    } else {
        format!("{shown}/")
    }
}
