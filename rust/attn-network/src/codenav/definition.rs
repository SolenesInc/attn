use std::collections::BTreeMap;

use attn_foundation::launchenv::look_path;
use attn_rt::files::{Fs, Outside};
use attn_rt::golang::filepath::{dir as folder_of, ext, is_abs, join, split_list};
use attn_rt::golang::quote;
use attn_rt::golang::text::to_lower;

use crate::json::{self, Raw, record};

record! {
    #[serde(deny_unknown_fields)]
    Definition {
        command: Vec<String> = "command",
        extensions: Vec<String> = "extensions",
        roots: Vec<String> = "roots" skip_serializing_if,
        settings: Raw = "settings" skip_serializing_if,
        prepare: Option<Prepare> = "prepare" skip_serializing_if,
        language_ids: BTreeMap<String, String> = "language_ids" skip_serializing_if,
    }

    /// What has to run in the workspace folder before the server starts, and the files whose change runs it again.
    #[serde(deny_unknown_fields)]
    Prepare {
        command: Vec<String> = "command",
        inputs: Vec<String> = "inputs",
    }
}

fn texts(all: &[&str]) -> Vec<String> {
    all.iter().map(ToString::to_string).collect()
}

fn builtin(command: &[&str], extensions: &[&str], roots: &[&str]) -> Definition {
    Definition {
        command: texts(command),
        extensions: texts(extensions),
        roots: texts(roots),
        ..Definition::default()
    }
}

pub fn builtins() -> Definitions {
    let mut typescript = builtin(
        &["typescript-language-server", "--stdio"],
        &[".ts", ".tsx", ".js", ".jsx", ".mjs", ".cjs", ".mts", ".cts"],
        &["tsconfig.json", "jsconfig.json", "package.json"],
    );
    let ids = [
        (".tsx", "typescriptreact"),
        (".js", "javascript"),
        (".mjs", "javascript"),
        (".cjs", "javascript"),
        (".jsx", "javascriptreact"),
    ];
    typescript.language_ids = ids.map(|(ext, id)| (ext.into(), id.into())).into();
    let python = builtin(
        &["pyright-langserver", "--stdio"],
        &[".py", ".pyi"],
        &["pyproject.toml", "setup.py", "setup.cfg"],
    );
    let definitions = [
        ("go", builtin(&["gopls"], &[".go"], &["go.work", "go.mod"])),
        ("typescript", typescript),
        (
            "rust",
            builtin(&["rust-analyzer"], &[".rs"], &["Cargo.toml"]),
        ),
        ("python", python),
    ];
    Definitions(definitions.map(|(name, def)| (name.into(), def)).into())
}

const UNDEFINED_LANGUAGES: [(&str, &[&str]); 11] = [
    ("java", &[".java"]),
    ("kotlin", &[".kt", ".kts"]),
    ("scala", &[".scala", ".sc"]),
    ("c", &[".c", ".h"]),
    ("cpp", &[".cc", ".cpp", ".cxx", ".hh", ".hpp", ".hxx"]),
    ("csharp", &[".cs"]),
    ("ruby", &[".rb"]),
    ("php", &[".php"]),
    ("swift", &[".swift"]),
    ("zig", &[".zig"]),
    ("elixir", &[".ex", ".exs"]),
];

pub fn no_definition(language: &str) -> String {
    format!("attn has no definition for {language}. Set one with `attn nav set`.")
}

pub fn parse_definition(value: &str) -> Result<Definition, String> {
    let def: Definition = json::read_first_object(value.as_bytes()).map_err(|err| {
        format!(r#"a server definition is JSON like {{"command": ["gopls"], "extensions": [".go"]}}: {err}"#)
    })?;
    if def
        .command
        .first()
        .is_none_or(|program| program.trim().is_empty())
    {
        return Err("a server definition needs a command: the server's program and its arguments, as a list".into());
    }
    if def.extensions.is_empty() {
        return Err(
            r#"a server definition needs extensions: the file extensions it serves, such as [".java"]"#.into(),
        );
    }
    if let Some(ext) = def.extensions.iter().find(|ext| !ext.starts_with('.')) {
        let ext = quote(ext);
        return Err(format!(
            r#"extension {ext} must start with a dot, such as ".java""#
        ));
    }
    if let Some(prepare) = &def.prepare {
        if prepare.command.is_empty() {
            return Err(
                "prepare needs a command, run from the workspace folder before the server starts"
                    .into(),
            );
        }
        if prepare.inputs.is_empty() {
            return Err(
                r#"prepare needs inputs: the files, as git pathspec globs such as "**/BUILD.bazel", whose change runs it again"#.into(),
            );
        }
    }
    Ok(def)
}

fn extension(path: &str) -> String {
    to_lower(ext(path))
}

impl Definition {
    fn serves(&self, path: &str) -> bool {
        self.extensions.contains(&extension(path))
    }

    pub(super) fn language_id<'a>(&'a self, language: &'a str, path: &str) -> &'a str {
        let id = self.language_ids.get(&extension(path));
        id.map_or(language, String::as_str)
    }

    /// The nearest folder above the file that holds one of the roots, or the repository.
    pub(super) fn workspace_folder(&self, fs: &Fs, repository: &str, path: &str) -> String {
        let below = format!("{repository}/");
        let mut dir = folder_of(path);
        loop {
            let holds = |root: &String| fs.metadata(join(&[&dir, root])).is_ok();
            if self.roots.iter().any(holds) {
                return dir;
            }
            if dir == repository || !dir.starts_with(&below) {
                return repository.into();
            }
            dir = folder_of(&dir);
        }
    }
}

/// By language.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Definitions(pub BTreeMap<String, Definition>);

impl Definitions {
    /// The first language, by name, that serves the file.
    pub fn language_of(&self, path: &str) -> Option<(&str, &Definition)> {
        let mut all = self.0.iter();
        all.find(|(_, def)| def.serves(path))
            .map(|(language, def)| (&language[..], def))
    }

    /// The language of a file that attn knows and has no server for.
    pub fn undefined_language_of(&self, path: &str) -> Option<&'static str> {
        if self.language_of(path).is_some() {
            return None;
        }
        let ext = extension(path);
        let known = UNDEFINED_LANGUAGES.iter();
        known
            .filter(|(language, _)| !self.0.contains_key(*language))
            .find(|(_, extensions)| extensions.contains(&&ext[..]))
            .map(|(language, _)| *language)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Missing {
    pub program: String,
    pub bin_dir: String,
}

impl std::fmt::Display for Missing {
    fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let Missing { program, bin_dir } = self;
        write!(
            to,
            "{program} is not in {bin_dir} or on PATH. Install it, or link it with `attn nav link <path-to-{program}>`"
        )
    }
}

impl std::error::Error for Missing {}

pub const SEARCH_PATH_ENV: &str = "ATTN_CODE_NAVIGATION_PATH";

fn search(fs: &Outside, program: &str) -> Option<String> {
    let Some(dirs) = std::env::var_os(SEARCH_PATH_ENV) else {
        return look_path(fs, program);
    };
    let dirs = dirs.to_string_lossy();
    let mut dirs = split_list(&dirs).into_iter();
    dirs.find_map(|dir| look_path(fs, &join(&[dir, program])))
}

pub fn locate(fs: &Outside, bin_dir: &str, program: &str) -> Result<String, Missing> {
    let missing = || Missing {
        program: program.into(),
        bin_dir: bin_dir.into(),
    };
    if is_abs(program) {
        let found = fs.metadata(program);
        return found.map(|_| program.into()).map_err(|_| missing());
    }
    let linked = join(&[bin_dir, program]);
    if fs.metadata(&linked).is_ok_and(|info| !info.is_dir()) {
        return Ok(linked);
    }
    search(fs, program).ok_or_else(missing)
}
