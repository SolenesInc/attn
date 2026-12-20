use std::path::Path;

// OpenCode v2.4.5, packages/core/src/shell/parse.ts: TWO_WORD, THREE_WORD and THREE_PAIR.
const TWO_WORD: &[&str] = &[
    "bazel",
    "brew",
    "bun",
    "cargo",
    "cdk",
    "cf",
    "cmake",
    "composer",
    "consul",
    "crictl",
    "deno",
    "docker",
    "eksctl",
    "firebase",
    "flyctl",
    "git",
    "go",
    "gradle",
    "helm",
    "heroku",
    "hugo",
    "ip",
    "kind",
    "kubectl",
    "kustomize",
    "make",
    "mc",
    "minikube",
    "mongosh",
    "mysql",
    "mvn",
    "ng",
    "npm",
    "npx",
    "nvm",
    "nx",
    "openssl",
    "pip",
    "pipenv",
    "pnpm",
    "poetry",
    "podman",
    "psql",
    "pulumi",
    "python",
    "pyenv",
    "rake",
    "rbenv",
    "redis-cli",
    "rustup",
    "serverless",
    "skaffold",
    "sls",
    "sst",
    "swift",
    "systemctl",
    "terraform",
    "tmux",
    "turbo",
    "ufw",
    "vault",
    "vercel",
    "volta",
    "wp",
    "yarn",
];
const THREE_WORD: &[&str] = &["aws", "az", "doctl", "gcloud", "gh", "sfdx"];
const THREE_PAIR: &[&str] = &[
    "bun run",
    "bun x",
    "cargo add",
    "cargo run",
    "consul kv",
    "deno task",
    "docker builder",
    "docker compose",
    "docker container",
    "docker image",
    "docker network",
    "docker volume",
    "eksctl create",
    "git config",
    "git remote",
    "git stash",
    "ip addr",
    "ip link",
    "ip netns",
    "ip route",
    "kind create",
    "kubectl kustomize",
    "kubectl rollout",
    "mc admin",
    "npm exec",
    "npm init",
    "npm run",
    "npm view",
    "openssl req",
    "openssl x509",
    "pnpm dlx",
    "pnpm exec",
    "pnpm run",
    "podman container",
    "podman image",
    "pulumi stack",
    "terraform workspace",
    "vault auth",
    "vault kv",
    "yarn dlx",
    "yarn run",
];

const RUNS_ITS_ARGUMENTS: &[&str] = &[
    "builtin", "command", "doas", "env", "eval", "exec", "nice", "nohup", "ssh", "sudo", "time",
    "timeout", "watch", "xargs",
];
const RUNS_CODE_GIVEN_WITH_AN_OPTION: &[&str] = &[
    "bash",
    "bun",
    "dash",
    "deno",
    "fish",
    "ksh",
    "lua",
    "node",
    "nodejs",
    "osascript",
    "perl",
    "php",
    "pwsh",
    "python",
    "python2",
    "python3",
    "Rscript",
    "ruby",
    "sh",
    "zsh",
];

pub struct Rendered {
    words: Vec<String>,
    text: String,
    ends: Vec<usize>,
    exact_only: bool,
}

impl Rendered {
    pub fn new(words: &[String]) -> Self {
        let words: Vec<String> = words.iter().map(|word| quote(word)).collect();
        let mut text = String::new();
        let mut ends = Vec::with_capacity(words.len());
        for word in &words {
            if !ends.is_empty() {
                text.push(' ');
            }
            text.push_str(word);
            ends.push(text.len());
        }
        Rendered {
            words,
            text,
            ends,
            exact_only: false,
        }
    }

    pub fn matches(&self, pattern: &str) -> bool {
        match pattern.strip_suffix(" *") {
            Some(head) if !self.exact_only => {
                self.ends.binary_search(&head.len()).is_ok() && self.text.starts_with(head)
            }
            Some(_) => false,
            None => self.text == pattern,
        }
    }
}

pub struct Command {
    rendered: Rendered,
    saved_words: usize,
}

impl Command {
    pub fn new(words: &[String]) -> Self {
        let mut rendered = Rendered::new(words);
        rendered.exact_only = runs_its_arguments(words);
        Command {
            rendered,
            saved_words: saved_words(words),
        }
    }

    pub fn matches(&self, pattern: &str) -> bool {
        self.rendered.matches(pattern)
    }

    pub fn words(&self) -> &[String] {
        &self.rendered.words
    }

    fn ladder(&self) -> Ladder {
        if self.rendered.exact_only {
            return Ladder {
                keeps: vec![0],
                pick: 0,
            };
        }
        let n = self.rendered.words.len();
        let mut keeps = vec![0];
        keeps.extend((1..=n as u32).rev());
        Ladder {
            keeps,
            pick: 1 + n - self.saved_words.min(n),
        }
    }
}

struct Ladder {
    keeps: Vec<u32>,
    pick: usize,
}

pub fn for_commands(commands: &[Command]) -> (Vec<Vec<u32>>, usize) {
    let ladders: Vec<Ladder> = commands.iter().map(Command::ladder).collect();
    let before = ladders.iter().map(|l| l.pick).max().unwrap_or(0);
    let after = ladders
        .iter()
        .map(|l| l.keeps.len() - 1 - l.pick)
        .max()
        .unwrap_or(0);
    let choices = (0..=before + after)
        .map(|step| {
            ladders
                .iter()
                .map(|l| {
                    l.keeps[(step + l.pick)
                        .saturating_sub(before)
                        .min(l.keeps.len() - 1)]
                })
                .collect()
        })
        .collect();
    (choices, before)
}

fn saved_words(words: &[String]) -> usize {
    let head = words[0].as_str();
    let pair = words.get(1).map(|second| format!("{head} {second}"));
    if pair.is_some_and(|pair| THREE_PAIR.contains(&pair.as_str())) || THREE_WORD.contains(&head) {
        3
    } else if TWO_WORD.contains(&head) {
        2
    } else {
        1
    }
}

fn runs_its_arguments(words: &[String]) -> bool {
    let program = Path::new(&words[0])
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("");
    RUNS_ITS_ARGUMENTS.contains(&program)
        || (RUNS_CODE_GIVEN_WITH_AN_OPTION.contains(&program)
            && words[1..].iter().any(|word| gives_code(word)))
}

fn gives_code(word: &str) -> bool {
    match word.strip_prefix("--") {
        Some(long) => matches!(long.split('=').next(), Some("command" | "eval" | "print")),
        None => word.starts_with('-') && word.contains(['c', 'e', 'E', 'p', 'r']),
    }
}

fn quote(word: &str) -> String {
    let plain = !word.is_empty()
        && !word.starts_with('=')
        && word
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_./:=@%+,".contains(c));
    if plain {
        word.to_string()
    } else {
        format!("'{}'", word.replace('\'', "'\\''"))
    }
}
