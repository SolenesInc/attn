use std::ops::Range;

use attn_ui::Tokens;
use attn_ui::blocks::MarkIn;
use pulldown_cmark::{Event, Parser, Tag, TagEnd};
use rune::{El, Link, Span};

use crate::markdown::ids::{self, Drawn, Ids};
use crate::references::{self, Subject};

#[derive(Clone, Debug, PartialEq)]
enum Mark {
    Strong,
    Emphasis,
    Code,
    Link(String),
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Line {
    pub(crate) text: String,
    marks: Vec<(Range<usize>, Mark)>,
}

impl Line {
    pub(crate) fn of(source: &str, ids: &Ids) -> Line {
        let mut line = parsed(source).unwrap_or_else(|| Line {
            text: source.to_owned(),
            marks: Vec::new(),
        });
        let urls = bare_urls(&line.text);
        line.link_where_free(urls);
        let named = ids::links(ids, &line.text);
        let (in_code, in_words) = named.into_iter().partition(|(at, _)| line.is_bare_code(at));
        line.link_where_free(in_words);
        line.marks
            .extend(in_code.into_iter().map(|(at, href)| (at, Mark::Link(href))));
        line
    }

    /// Text that somebody typed, whose markup stays as it is.
    pub(crate) fn written(text: &str, ids: &Ids) -> Line {
        let named = ids::links(ids, text).into_iter();
        Line {
            text: text.to_owned(),
            marks: named.map(|(at, href)| (at, Mark::Link(href))).collect(),
        }
    }

    /// The line with a name in front, with a dot between the two.
    pub(crate) fn after(mut self, name: &str) -> Line {
        if self.text.is_empty() {
            self.text = name.to_owned();
            return self;
        }
        let lead = format!("{name} · ");
        for (at, _) in &mut self.marks {
            *at = at.start + lead.len()..at.end + lead.len();
        }
        self.text.insert_str(0, &lead);
        self
    }

    pub(crate) fn plain(source: &str) -> String {
        parsed(source).map_or_else(|| source.to_owned(), |line| line.text)
    }

    pub(crate) fn drawn(&self, el: El, ids: &Ids, t: &Tokens) -> El {
        if self.marks.is_empty() {
            return el;
        }
        let mut cuts: Vec<usize> = self
            .marks
            .iter()
            .flat_map(|(at, _)| [at.start, at.end])
            .collect();
        cuts.sort_unstable();
        cuts.dedup();
        let spans: Vec<Span> = cuts
            .windows(2)
            .filter_map(|run| {
                let mut marks: Vec<&Mark> = self
                    .marks
                    .iter()
                    .filter(|(at, _)| at.start <= run[0] && run[1] <= at.end)
                    .map(|(_, mark)| mark)
                    .collect();
                marks.sort_by_key(|mark| matches!(mark, Mark::Link(_)));
                let linked = marks.iter().any(|mark| matches!(mark, Mark::Link(_)));
                (!marks.is_empty()).then(|| {
                    marks
                        .into_iter()
                        .fold(Span::new(run[0], run[1]), |span, mark| match mark {
                            Mark::Strong => attn_ui::system::strong_span(span, Some(t)),
                            Mark::Emphasis => span.italic(),
                            Mark::Code if linked => span.mono(),
                            Mark::Code => attn_ui::system::code_span(span, Some(t)),
                            Mark::Link(href) => match ids.drawn(href) {
                                Drawn::Ordinary => span.color(t.accent).underline(t.accent),
                                Drawn::Marked(_) => ids::span(span, t),
                                Drawn::Gone => span,
                            },
                        })
                })
            })
            .collect();
        let code = self
            .marks
            .iter()
            .filter(|(at, mark)| {
                matches!(mark, Mark::Code) && !self.links().any(|(linked, _)| linked == at)
            })
            .map(|(at, _)| at.clone());
        let el = attn_ui::system::whole_code(el.spans(spans), &self.text, code);
        self.links().fold(el, |el, (at, href)| {
            let link = Link::new(at.clone(), href);
            match (ids.drawn(href), references::subject(href)) {
                (Drawn::Gone, _) => el,
                (Drawn::Ordinary, _) => el.link(link.help(href.to_owned())),
                (Drawn::Marked(mark), subject) => {
                    let words = &self.text[at.clone()];
                    let named = subject.filter(|target| !references::is_id_of(target, words, ids));
                    let link = match named {
                        Some(Subject::Seed(seed)) => {
                            link.help(format!("Open {seed} in the Garden"))
                        }
                        _ => link,
                    };
                    el.inline_icon(at.start, mark.icon(MarkIn::Reading, t))
                        .link(link)
                }
            }
        })
    }

    pub(crate) fn has_links(&self) -> bool {
        self.links().next().is_some()
    }

    pub(super) fn links(&self) -> impl Iterator<Item = (&Range<usize>, &str)> {
        self.marks.iter().filter_map(|(at, mark)| match mark {
            Mark::Link(href) => Some((at, href.as_str())),
            _ => None,
        })
    }

    fn is_bare_code(&self, at: &Range<usize>) -> bool {
        let mut code = self.marks.iter();
        let mut linked = self.links();
        code.any(|(marked, mark)| matches!(mark, Mark::Code) && marked == at)
            && !linked.any(|(linked, _)| linked.start < at.end && at.start < linked.end)
    }

    fn link_where_free(&mut self, found: Vec<(Range<usize>, String)>) {
        for (at, href) in found {
            let taken = self.marks.iter().any(|(marked, mark)| {
                matches!(mark, Mark::Code | Mark::Link(_))
                    && marked.start < at.end
                    && at.start < marked.end
            });
            if !taken {
                self.marks.push((at, Mark::Link(href)));
            }
        }
    }
}

fn parsed(source: &str) -> Option<Line> {
    let mut text = String::new();
    let mut marks = Vec::new();
    let mut open: Vec<(usize, Mark)> = Vec::new();
    let mut paragraphs = 0;
    for event in Parser::new(source) {
        match event {
            Event::Start(Tag::Paragraph) => paragraphs += 1,
            Event::End(TagEnd::Paragraph) => {}
            Event::Start(Tag::Strong) => open.push((text.len(), Mark::Strong)),
            Event::Start(Tag::Emphasis) => open.push((text.len(), Mark::Emphasis)),
            Event::Start(Tag::Link { dest_url, .. }) => {
                open.push((text.len(), Mark::Link(dest_url.into_string())))
            }
            Event::End(TagEnd::Strong | TagEnd::Emphasis | TagEnd::Link) => {
                let (start, mark) = open.pop()?;
                if start < text.len() {
                    marks.push((start..text.len(), mark));
                }
            }
            Event::Code(code) => {
                let start = text.len();
                text.push_str(&code);
                marks.push((start..text.len(), Mark::Code));
            }
            Event::Text(words) | Event::InlineHtml(words) => text.push_str(&words),
            Event::SoftBreak | Event::HardBreak => text.push(' '),
            Event::Start(Tag::Image { .. }) | Event::End(TagEnd::Image) => {}
            _ => return None,
        }
    }
    (paragraphs == 1).then_some(Line { text, marks })
}

fn bare_urls(text: &str) -> Vec<(Range<usize>, String)> {
    let mut found = Vec::new();
    let mut from = 0;
    while let Some(at) = text[from..].find("http").map(|at| from + at) {
        let rest = &text[at..];
        let starts_word = text[..at]
            .chars()
            .next_back()
            .is_none_or(|c| c.is_whitespace() || "(<\"'".contains(c));
        if !starts_word || !(rest.starts_with("https://") || rest.starts_with("http://")) {
            from = at + 4;
            continue;
        }
        let mut url = &rest[..rest.find(char::is_whitespace).unwrap_or(rest.len())];
        loop {
            let unbalanced =
                url.ends_with(')') && url.matches(')').count() > url.matches('(').count();
            let closes = url.ends_with(['.', ',', ';', ':', '!', '?', '\'', '"', '>']);
            if !(unbalanced || closes) {
                break;
            }
            url = &url[..url.len() - 1];
        }
        let end = at + url.len();
        if url.len() > "https://".len() {
            found.push((at..end, url.to_owned()));
        }
        from = end.max(at + 4);
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    type Case = (
        &'static str,
        &'static str,
        &'static [(&'static str, &'static str)],
    );

    fn read(source: &str) -> (String, Vec<(String, &'static str)>) {
        let line = Line::of(source, &Ids::default());
        let marks = line
            .marks
            .iter()
            .map(|(at, mark)| {
                let kind = match mark {
                    Mark::Strong => "strong",
                    Mark::Emphasis => "emphasis",
                    Mark::Code => "code",
                    Mark::Link(_) => "link",
                };
                (line.text[at.clone()].to_owned(), kind)
            })
            .collect();
        (line.text, marks)
    }

    #[test]
    fn a_line_shows_its_words_without_markup_and_marks_what_the_markup_marked() {
        let cases: &[Case] = &[
            (
                "Open https://auth.openai.com/codex/device and enter the code **Z5RI-IDLV2**, then answer here.",
                "Open https://auth.openai.com/codex/device and enter the code Z5RI-IDLV2, then answer here.",
                &[
                    ("Z5RI-IDLV2", "strong"),
                    ("https://auth.openai.com/codex/device", "link"),
                ],
            ),
            (
                "Run `attn seed show` or read [the notes](https://example.com/n).",
                "Run attn seed show or read the notes.",
                &[("attn seed show", "code"), ("the notes", "link")],
            ),
            (
                "*Postgres* — kept",
                "Postgres — kept",
                &[("Postgres", "emphasis")],
            ),
            (
                "See (https://example.com/a_(b)).",
                "See (https://example.com/a_(b)).",
                &[("https://example.com/a_(b)", "link")],
            ),
            (
                "`https://example.com` stays code",
                "https://example.com stays code",
                &[("https://example.com", "code")],
            ),
            (
                "**[bold link](https://a.example)**",
                "bold link",
                &[("bold link", "link"), ("bold link", "strong")],
            ),
            ("Plain words", "Plain words", &[]),
            ("2 \\* 3 is six", "2 * 3 is six", &[]),
            ("# Not a heading here", "# Not a heading here", &[]),
            ("- a list item", "- a list item", &[]),
        ];
        for (source, text, marks) in cases {
            let (shown, found) = read(source);
            assert_eq!(&shown, text, "{source}");
            let found: Vec<(&str, &str)> = found
                .iter()
                .map(|(at, kind)| (at.as_str(), *kind))
                .collect();
            assert_eq!(&found, marks, "{source}");
        }
    }
}
