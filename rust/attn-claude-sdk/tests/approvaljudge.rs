use attn_claude_sdk::approvaljudge::{Call, FETCH, Rule, SHELL, Verdict, judge, patterns};

const UNREADABLE: &[&str] = &["unreadable"];

fn shell(command: &str) -> Call {
    call(SHELL, command, "")
}

fn fetch(url: &str) -> Call {
    call(FETCH, "", url)
}

fn call(tool: &str, command: &str, url: &str) -> Call {
    Call {
        tool: tool.into(),
        command: command.into(),
        url: url.into(),
    }
}

fn rules(rules: &[(&str, &str)]) -> Vec<Rule> {
    rules
        .iter()
        .map(|(tool, pattern)| Rule {
            tool: (*tool).into(),
            pattern: (*pattern).into(),
        })
        .collect()
}

struct Read {
    allowed_by: Option<usize>,
    commands: Vec<Vec<String>>,
    choices: Vec<Vec<u32>>,
    rendered: Vec<Vec<String>>,
    pick: usize,
}

fn read(call: &Call, rules: &[Rule]) -> Read {
    let (allowed_by, commands, choices, pick) = match judge(call, rules) {
        Verdict::Allowed { rule } => (Some(rule), Vec::new(), Vec::new(), 0),
        Verdict::Ask {
            commands,
            choices,
            pick,
        } => (None, commands, choices, pick),
    };
    Read {
        allowed_by,
        rendered: choices.iter().map(|c| patterns(&commands, c)).collect(),
        commands,
        choices,
        pick,
    }
}

#[test]
fn a_rule_allows_a_call_only_when_it_covers_every_command_and_otherwise_the_card_asks() {
    let rules = rules(&[
        (SHELL, "git push *"),
        (SHELL, "ls"),
        (FETCH, "https://example.com"),
        ("Edit", ""),
    ]);
    let cases: &[(Call, Option<usize>, &[&[&str]])] = &[
        (shell("git push origin main"), Some(0), &[]),
        (shell("git push"), Some(0), &[]),
        (shell("ls && git push origin main"), Some(1), &[]),
        (shell("bash -lc 'ls'"), Some(1), &[]),
        (
            shell("ls -la"),
            None,
            &[&["ls -la"], &["ls -la *"], &["ls *"]],
        ),
        (
            shell("git pushx"),
            None,
            &[&["git pushx"], &["git pushx *"], &["git *"]],
        ),
        (
            shell("ls && rm x"),
            None,
            &[&["rm x"], &["rm x *"], &["rm *"]],
        ),
        (shell("ls $(pwd)"), None, &[]),
        (fetch("https://example.com/docs?page=2"), Some(2), &[]),
        (
            fetch("https://example.org/docs"),
            None,
            &[&["https://example.org"]],
        ),
        (fetch("https://example.com@evil.com/"), None, &[]),
        (fetch("https://example.com?q=1"), Some(2), &[]),
        (fetch(r"https://example.com\@evil.com/"), Some(2), &[]),
        (
            fetch("http://example.com/"),
            None,
            &[&["http://example.com"]],
        ),
        (
            fetch("HTTPS://Example.com:8443/x"),
            None,
            &[&["HTTPS://Example.com:8443"]],
        ),
        (fetch("https://exa mple.com/"), None, &[]),
        (fetch("https://*.com/"), None, &[]),
        (fetch("ftp://example.com/"), None, &[]),
        (shell(""), None, &[]),
        (shell("# only a comment"), None, &[]),
        (call("Edit", "", ""), Some(3), &[]),
        (call("Write", "", ""), None, &[&[""]]),
    ];
    for (call, allowed_by, choices) in cases {
        let got = read(call, &rules);
        let what = format!("{} {} {}", call.tool, call.command, call.url);
        assert_eq!(got.allowed_by, *allowed_by, "{what}");
        assert_eq!(got.rendered, *choices, "{what}");
    }
}

#[test]
fn a_wildcard_rule_never_allows_a_program_running_code_it_was_given() {
    let rules = rules(&[
        (SHELL, "bash *"),
        (SHELL, "node *"),
        (SHELL, "true"),
        (SHELL, "sudo ls"),
    ]);
    for command in [
        "bash ./install.sh",
        "node server.js",
        "true && bash x",
        "sudo ls",
    ] {
        assert!(
            read(&shell(command), &rules).allowed_by.is_some(),
            "{command}"
        );
    }
    for command in [
        "bash -ec 'rm x'",
        "bash -c 'rm -rf x' extra",
        "node -e 'x()'",
        "node -p 'x()'",
        "node --eval=x",
        "true && bash -c 'rm -rf x' extra",
        "sudo ls -la",
    ] {
        assert_eq!(read(&shell(command), &rules).allowed_by, None, "{command}");
    }
}

#[test]
fn the_pick_is_the_pattern_open_code_saves() {
    let two = "bazel brew bun cargo cdk cf cmake composer consul crictl deno docker eksctl firebase flyctl git go gradle helm heroku hugo ip kind kubectl kustomize make mc minikube mongosh mysql mvn ng npm npx nvm nx openssl pip pipenv pnpm poetry podman psql pulumi python pyenv rake rbenv redis-cli rustup serverless skaffold sls sst swift systemctl terraform tmux turbo ufw vault vercel volta wp yarn";
    let three = "aws az doctl gcloud gh sfdx";
    let pairs = [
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
    let mut saves: Vec<(String, String)> = [
        ("ls -la src", "ls *"),
        ("rm -rf build", "rm *"),
        ("git", "git *"),
        ("gh pr", "gh pr *"),
        ("git status", "git status *"),
        ("cargo build x", "cargo build *"),
    ]
    .map(|(command, save)| (command.to_string(), save.to_string()))
    .to_vec();
    for program in two.split(' ') {
        saves.push((
            format!("{program} one two three"),
            format!("{program} one *"),
        ));
    }
    for program in three.split(' ') {
        saves.push((
            format!("{program} one two three"),
            format!("{program} one two *"),
        ));
    }
    for pair in pairs {
        saves.push((format!("{pair} one two"), format!("{pair} one *")));
    }
    for (command, save) in saves {
        let got = read(&shell(&command), &[]);
        assert_eq!(got.rendered.get(got.pick), Some(&vec![save]), "{command}");
    }
}

#[test]
fn choices_run_from_the_exact_command_to_its_first_word() {
    let exact: &[(Call, &[&[&str]], &[&[u32]], usize)] = &[
        (
            shell("git status -s"),
            &[&["git", "status", "-s"]],
            &[&[0], &[3], &[2], &[1]],
            2,
        ),
        (
            shell("ls && echo 'a b'"),
            &[&["ls"], &["echo", "'a b'"]],
            &[&[0, 0], &[0, 2], &[1, 1]],
            2,
        ),
        (fetch("https://h/x"), &[&["https://h"]], &[&[0]], 0),
        (call("Write", "", ""), &[&[]], &[&[0]], 0),
    ];
    for (call, commands, choices, pick) in exact {
        let got = read(call, &[]);
        assert_eq!(got.commands, *commands, "{}", call.command);
        assert_eq!(got.choices, *choices, "{}", call.command);
        assert_eq!(got.pick, *pick, "{}", call.command);
    }
    let ladders: &[(&str, &[&[&str]], usize)] = &[
        ("ls", &[&["ls"], &["ls *"]], 1),
        (
            "git push origin main",
            &[
                &["git push origin main"],
                &["git push origin main *"],
                &["git push origin *"],
                &["git push *"],
                &["git *"],
            ],
            3,
        ),
        (
            "git commit -m \"it's fixed\"",
            &[
                &["git commit -m 'it'\\''s fixed'"],
                &["git commit -m 'it'\\''s fixed' *"],
                &["git commit -m *"],
                &["git commit *"],
                &["git *"],
            ],
            3,
        ),
        (
            "git push origin main && npm run build",
            &[
                &["git push origin main", "npm run build"],
                &["git push origin main *", "npm run build"],
                &["git push origin *", "npm run build"],
                &["git push *", "npm run build *"],
                &["git *", "npm run *"],
                &["git *", "npm *"],
            ],
            3,
        ),
        (
            "ls a && ls b",
            &[&["ls a", "ls b"], &["ls a *", "ls b *"], &["ls *"]],
            2,
        ),
        ("ls a; ls a", &[&["ls a"], &["ls a *"], &["ls *"]], 2),
    ];
    for (command, choices, pick) in ladders {
        let got = read(&shell(command), &[]);
        assert_eq!(got.rendered, *choices, "{command}");
        assert_eq!(got.pick, *pick, "{command}");
    }
}

#[test]
fn a_program_that_runs_its_arguments_gets_only_the_exact_pattern() {
    let cases = [
        ("bash -c ls x", "bash -c ls x"),
        ("sh -c ls x", "sh -c ls x"),
        ("zsh -lc ls x", "zsh -lc ls x"),
        ("/bin/bash -c ls x", "/bin/bash -c ls x"),
        ("env FOO=1 ls", "env FOO=1 ls"),
        ("sudo rm -rf build", "sudo rm -rf build"),
        ("/usr/bin/sudo ls", "/usr/bin/sudo ls"),
        ("xargs rm", "xargs rm"),
        ("eval ls", "eval ls"),
        ("exec ls", "exec ls"),
        ("nohup ls", "nohup ls"),
        ("timeout 5 ls", "timeout 5 ls"),
        ("nice ls", "nice ls"),
        ("watch ls", "watch ls"),
        ("ssh host ls", "ssh host ls"),
        ("python -c 'print(1)'", "python -c 'print(1)'"),
        ("python3 -c pass", "python3 -c pass"),
        ("node -e 'go()'", "node -e 'go()'"),
        ("perl -ne 'print'", "perl -ne print"),
        ("ruby -e 'p 1'", "ruby -e 'p 1'"),
        ("perl -E x", "perl -E x"),
        ("python -cprint", "python -cprint"),
        ("bash --command ls", "bash --command ls"),
        ("node --eval=x", "node --eval=x"),
        ("node -p x", "node -p x"),
        ("php -r x", "php -r x"),
        ("Rscript -e x", "Rscript -e x"),
    ];
    for (command, exact) in cases {
        let got = read(&shell(command), &[]);
        assert_eq!(got.rendered, [[exact]], "{command}");
        assert_eq!(got.pick, 0, "{command}");
    }
    let got = read(&shell("ls && sudo ls"), &[]);
    assert_eq!(got.rendered, [["ls", "sudo ls"], ["ls *", "sudo ls"]]);
    assert_eq!(got.pick, 1);
    for (command, pick) in [
        ("python script.py", "python script.py *"),
        ("node server.js", "node *"),
        ("bash ./install.sh", "bash *"),
    ] {
        let got = read(&shell(command), &[]);
        assert_eq!(got.rendered[got.pick], [pick], "{command}");
    }
}

#[test]
fn the_reader_reads_only_literal_commands_and_calls_the_rest_unreadable() {
    let cases: &[(&str, &[&str])] = &[
        ("ls -1", &["ls -1"]),
        (
            "ls && pwd; echo 'hi there' | wc -l",
            &["ls", "pwd", "echo 'hi there'", "wc -l"],
        ),
        ("make || make clean", &["make", "make clean"]),
        ("git status\ngit diff", &["git status", "git diff"]),
        ("echo hi & echo bye", UNREADABLE),
        ("ls &&", UNREADABLE),
        ("&& ls", UNREADABLE),
        ("ls ;; pwd", UNREADABLE),
        ("ls | | wc", UNREADABLE),
        ("", UNREADABLE),
        ("# only a comment", UNREADABLE),
        ("ls # and a comment", UNREADABLE),
        ("echo \"hello world\"", &["echo 'hello world'"]),
        ("echo \"/usr\"'/'\"local\"/bin", &["echo /usr/local/bin"]),
        ("rg -n \"foo\" -g\"*.py\"", &["rg -n foo '-g*.py'"]),
        (
            "git commit -m \"it's fixed\"",
            &["git commit -m 'it'\\''s fixed'"],
        ),
        (
            "git commit -m \"line1\nline2\"",
            &["git commit -m 'line1\nline2'"],
        ),
        (
            "echo \"~HOME\" 'HEAD~1' \"=sh\" '*?[]'",
            &["echo '~HOME' 'HEAD~1' '=sh' '*?[]'"],
        ),
        ("echo 123 456", &["echo 123 456"]),
        ("echo \"naïve ✓\" ''", &["echo 'naïve ✓' ''"]),
        ("docker run \\\n  --rm img", &["docker run --rm img"]),
        ("git status\\\nfoo", UNREADABLE),
        ("./scripts/test\\\n-evil a", UNREADABLE),
        ("./scripts/test\\\t-evil a", UNREADABLE),
        ("\\ ls", UNREADABLE),
        ("\\\tls", UNREADABLE),
        ("ls \\\tx", UNREADABLE),
        ("ls \\ x", UNREADABLE),
        ("ls 'a'\\ 'b'", UNREADABLE),
        ("ls && \\ ls", UNREADABLE),
        ("ls\n\\\n rm -rf x", UNREADABLE),
        ("ls\n\\\n\trm -rf x", UNREADABLE),
        ("\u{feff}./scripts/test a", UNREADABLE),
        ("\u{feff}", UNREADABLE),
        ("\u{feff}\n./scripts/test a", UNREADABLE),
        ("ls \\\n -l", &["ls -l"]),
        ("ls \\\n\\\n -l", &["ls -l"]),
        ("ls\u{b}foo", UNREADABLE),
        ("ls\u{c}foo", UNREADABLE),
        ("rm -rf build\r", UNREADABLE),
        ("echo ?", UNREADABLE),
        ("echo a^b", UNREADABLE),
        ("ls [a]", UNREADABLE),
        ("echo =sh", UNREADABLE),
        ("echo \"a\\\"b\"", UNREADABLE),
        ("echo \"a\\\\b\"", UNREADABLE),
        ("echo \"a\\`b\"", UNREADABLE),
        ("echo \"a\\\nb\"", UNREADABLE),
        ("echo \"$HOME\"", UNREADABLE),
        ("echo \"hi ${USER}\"", UNREADABLE),
        ("echo \"\\$HOME\"", UNREADABLE),
        ("echo $'a\\tb'", UNREADABLE),
        ("find . -de\\lete", UNREADABLE),
        ("echo 'it'\\''s'", UNREADABLE),
        ("echo $(pwd)", UNREADABLE),
        ("rg -g\"$(pwd)\" pattern", UNREADABLE),
        ("echo `pwd`", UNREADABLE),
        ("diff <(ls a) <(ls b)", UNREADABLE),
        ("tee >(wc -l)", UNREADABLE),
        ("ls > out.txt", UNREADABLE),
        ("ls >> log", UNREADABLE),
        ("ls 2>&1", UNREADABLE),
        ("cat < in.txt", UNREADABLE),
        ("ls &> /dev/null", UNREADABLE),
        ("cat <<EOF\nhi\nEOF", UNREADABLE),
        ("cat <<< hi", UNREADABLE),
        ("(ls)", UNREADABLE),
        ("ls || (pwd && echo hi)", UNREADABLE),
        ("{ ls; }", UNREADABLE),
        ("if true; then ls; fi", UNREADABLE),
        ("for f in a b; do echo $f; done", UNREADABLE),
        ("while true; do ls; done", UNREADABLE),
        ("case x in a) ls;; esac", UNREADABLE),
        ("[[ -f x ]] && ls", UNREADABLE),
        ("! ls", UNREADABLE),
        ("f() { ls; }; f", UNREADABLE),
        ("function f { ls; }", UNREADABLE),
        ("$CMD arg", UNREADABLE),
        ("${CMD} arg", UNREADABLE),
        ("FOO=bar ls", UNREADABLE),
        ("export FOO=bar", UNREADABLE),
        ("ls $DIR", UNREADABLE),
        ("ls *.go", UNREADABLE),
        ("echo ~", UNREADABLE),
        ("cd ~/src", UNREADABLE),
        ("echo HEAD~1", UNREADABLE),
        ("find . -{delete,print}", UNREADABLE),
        ("bash -lc 'git status && ls'", &["git status", "ls"]),
        ("/bin/zsh -lc 'npm test'", &["npm test"]),
        ("sh -c ls", &["ls"]),
        ("bash -lc \"bash -c 'ls -la'\"", &["ls -la"]),
        ("bash -lc 'ls $(pwd)'", UNREADABLE),
        ("bash -lc 'ls > out'", UNREADABLE),
        ("bash -lc ls extra", &["bash -lc ls extra"]),
        ("bash script.sh", &["bash script.sh"]),
    ];
    for (command, commands) in cases {
        let got = read(&shell(command), &[]);
        let read: Vec<&str> = match got.rendered.first() {
            Some(first) => first.iter().map(String::as_str).collect(),
            None => UNREADABLE.to_vec(),
        };
        assert_eq!(read, *commands, "{command:?}");
    }
}
