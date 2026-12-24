const MAX_BRIEF_TITLE_CHARS: usize = 80;

/// The first heading of a brief outside its code, else its first line with text.
pub fn title_from_brief(brief: &str) -> String {
    let mut title = "";
    let mut fence: Option<Fence> = None;
    for line in brief.split('\n') {
        if title.is_empty() {
            title = line.trim();
        }
        if let Some(open) = &fence {
            if open.closes(line) {
                fence = None;
            }
            continue;
        }
        fence = Fence::opened_by(line);
        if fence.is_some() {
            continue;
        }
        let heading = heading(line);
        if !heading.is_empty() {
            title = heading;
            break;
        }
    }
    let title: Vec<&str> = title.split_whitespace().collect();
    let title = title.join(" ");
    let Some((limit, next)) = title.char_indices().nth(MAX_BRIEF_TITLE_CHARS) else {
        return title;
    };
    let cut = match next {
        ' ' => limit,
        _ => title[..limit].rfind(' ').unwrap_or(limit),
    };
    title[..cut].into()
}

fn heading(line: &str) -> &str {
    let rest = line.trim_start_matches('#');
    let hashes = line.len() - rest.len();
    if !(1..=6).contains(&hashes) || !rest.starts_with([' ', '\t']) {
        return "";
    }
    let rest = rest.trim_end_matches([' ', '\t', '\r']);
    let open = rest.trim_end_matches('#');
    match open.ends_with([' ', '\t']) {
        true => open.trim(),
        false => rest.trim(),
    }
}

struct Fence {
    marker: char,
    length: usize,
}

impl Fence {
    fn opened_by(line: &str) -> Option<Fence> {
        let (fence, rest) = fence_line(line)?;
        (fence.marker != '`' || !rest.contains('`')).then_some(fence)
    }

    fn closes(&self, line: &str) -> bool {
        fence_line(line).is_some_and(|(fence, rest)| {
            fence.marker == self.marker
                && fence.length >= self.length
                && rest.trim_matches([' ', '\t', '\r']).is_empty()
        })
    }
}

fn fence_line(line: &str) -> Option<(Fence, &str)> {
    let unindented = line.trim_start_matches(' ');
    if line.len() - unindented.len() > 3 {
        return None;
    }
    let marker = unindented
        .chars()
        .next()
        .filter(|c| matches!(c, '`' | '~'))?;
    let rest = unindented.trim_start_matches(marker);
    let length = unindented.len() - rest.len();
    (length >= 3).then_some((Fence { marker, length }, rest))
}
