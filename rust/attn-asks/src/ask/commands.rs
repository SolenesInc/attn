use attn_markdown::goldmark::{Kind, parse_with_cell_paragraphs};
use attn_protocol::Ask;
use attn_protocol::go_values::ASK_SHELLS;

pub const SHELLS: [&str; 3] = ["bash", "zsh", "fish"];

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Command {
    pub index: usize,
    pub text: String,
    pub host: String,
    pub folder: String,
    pub shell: String,
    pub tail: bool,
    pub file: String,
}

#[derive(Default)]
pub(super) struct BlockWords {
    shell: String,
    tail: bool,
    file: String,
}

pub(super) fn read_block_words(language: &str, words: &[&str]) -> Result<BlockWords, String> {
    let mut read = BlockWords::default();
    for &word in words {
        let (name, value) = word.split_once('=').unwrap_or((word, ""));
        match name {
            "shell" if SHELLS.contains(&value) => read.shell = value.into(),
            "shell" => {
                return Err(format!(
                    "a {language} block runs in bash, zsh or fish: write shell=bash, shell=zsh or shell=fish, not {word}"
                ));
            }
            "report" if word == "report=tail" => read.tail = true,
            "report" => {
                return Err(format!(
                    "a {language} block reports its exit status and duration; write report=tail to also send its last lines, not {word}"
                ));
            }
            "file" if !value.is_empty() => read.file = value.into(),
            "file" => {
                return Err(format!(
                    "a {language} block names the file it makes with file=<path>, relative to its folder or from ~/; {word} names none"
                ));
            }
            _ => {
                return Err(format!(
                    "a {language} block takes shell=, report=tail and file= after its machine path; attn does not know {word}"
                ));
            }
        }
    }
    Ok(read)
}

pub fn commands(ask: &Ask) -> Vec<Command> {
    let mut found = Vec::new();
    for markdown in ask.parts.iter().filter_map(|part| part.markdown.as_ref()) {
        let markdown = markdown.replace("\r\n", "\n");
        let source = markdown.as_bytes();
        let document = parse_with_cell_paragraphs(&markdown);
        let tree = &document.tree;
        for node in tree.within(document.root) {
            let Kind::FencedCodeBlock { info: Some(info) } = tree.kind(node) else {
                continue;
            };
            let info = info.text(source);
            let fields: Vec<&str> = info.split_whitespace().collect();
            let Some((&language, rest)) = fields.split_first() else {
                continue;
            };
            if !ASK_SHELLS.contains(&language) {
                continue;
            }
            let lines = tree.lines(node).iter().map(|line| line.text(source));
            let mut command = Command {
                index: found.len() + 1,
                text: lines.collect::<String>().trim_end_matches('\n').into(),
                host: ask.host.clone().unwrap_or_default(),
                folder: ask
                    .cwd
                    .as_ref()
                    .map(|cwd| cwd.as_unverified_str().to_owned())
                    .unwrap_or_default(),
                ..Command::default()
            };
            if command.folder.is_empty() {
                command.folder = ask.base_dir.clone();
            }
            if let Some((&place, words)) = rest.split_first() {
                let mut references = ask.references.iter().flatten();
                let named = references.find(|reference| {
                    reference.kind == attn_protocol::AskReferenceKind::Command
                        && reference.text == place
                });
                if let Some(named) = named {
                    command.host = named.host.clone().unwrap_or_default();
                    command.folder = named.path.clone();
                }
                let words = read_block_words(language, words).unwrap_or_default();
                (command.shell, command.tail, command.file) = (words.shell, words.tail, words.file);
            }
            found.push(command);
        }
    }
    found
}
