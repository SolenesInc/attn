//go:build (darwin && arm64) || (linux && amd64) || (linux && arm64)

package approvaljudge

import (
	"fmt"
	"slices"
	"strings"
	"testing"
)

func judge(t *testing.T, call Call, rules ...Rule) Verdict {
	t.Helper()
	verdict, err := Judge(call, rules)
	if err != nil {
		t.Fatalf("Judge(%+v) failed: %v", call, err)
	}
	return verdict
}

func shell(command string) Call { return Call{Tool: Shell, Command: command} }

func patterns(v Verdict) [][]string {
	rendered := make([][]string, len(v.Choices))
	for i, choice := range v.Choices {
		for c, keep := range choice {
			pattern := strings.Join(v.Commands[c], " ")
			if keep > 0 {
				pattern = strings.Join(v.Commands[c][:keep], " ") + " *"
			}
			if !slices.Contains(rendered[i], pattern) {
				rendered[i] = append(rendered[i], pattern)
			}
		}
	}
	return rendered
}

func choices(v Verdict) string { return fmt.Sprintf("%q", patterns(v)) }

func TestARuleAllowsACallOnlyWhenItCoversEveryCommandAndOtherwiseTheCardAsks(t *testing.T) {
	rules := []Rule{
		{Tool: Shell, Pattern: "git push *"},
		{Tool: Shell, Pattern: "ls"},
		{Tool: Fetch, Pattern: "https://example.com"},
		{Tool: "Edit", Pattern: ""},
	}
	for _, tc := range []struct {
		call      Call
		allowedBy *Rule
		choices   [][]string
	}{
		{call: shell("git push origin main"), allowedBy: &rules[0]},
		{call: shell("git push"), allowedBy: &rules[0]},
		{call: shell("ls && git push origin main"), allowedBy: &rules[1]},
		{call: shell("bash -lc 'ls'"), allowedBy: &rules[1]},
		{call: shell("ls -la"), choices: [][]string{{"ls -la"}, {"ls -la *"}, {"ls *"}}},
		{call: shell("git pushx"), choices: [][]string{{"git pushx"}, {"git pushx *"}, {"git *"}}},
		{call: shell("ls && rm x"), choices: [][]string{{"rm x"}, {"rm x *"}, {"rm *"}}},
		{call: shell("ls $(pwd)")},
		{call: Call{Tool: Fetch, URL: "https://example.com/docs?page=2"}, allowedBy: &rules[2]},
		{call: Call{Tool: Fetch, URL: "https://example.org/docs"}, choices: [][]string{{"https://example.org"}}},
		{call: Call{Tool: Fetch, URL: "https://example.com@evil.com/"}},
		{call: Call{Tool: Fetch, URL: "https://example.com?q=1"}, allowedBy: &rules[2]},
		{call: Call{Tool: Fetch, URL: `https://example.com\@evil.com/`}, allowedBy: &rules[2]},
		{call: Call{Tool: Fetch, URL: "http://example.com/"}, choices: [][]string{{"http://example.com"}}},
		{call: Call{Tool: Fetch, URL: "HTTPS://Example.com:8443/x"}, choices: [][]string{{"HTTPS://Example.com:8443"}}},
		{call: Call{Tool: Fetch, URL: "https://exa mple.com/"}},
		{call: Call{Tool: Fetch, URL: "https://*.com/"}},
		{call: Call{Tool: Fetch, URL: "ftp://example.com/"}},
		{call: shell("")},
		{call: shell("# only a comment")},
		{call: Call{Tool: "Edit"}, allowedBy: &rules[3]},
		{call: Call{Tool: "Write"}, choices: [][]string{{""}}},
	} {
		got := judge(t, tc.call, rules...)
		if want := fmt.Sprintf("%q", tc.choices); got.Rule != tc.allowedBy || choices(got) != want {
			t.Errorf("%+v: got rule %+v choices %s, want rule %+v choices %s", tc.call, got.Rule, choices(got), tc.allowedBy, want)
		}
	}
}

func TestAWildcardRuleNeverAllowsAProgramRunningCodeItWasGiven(t *testing.T) {
	rules := []Rule{{Tool: Shell, Pattern: "bash *"}, {Tool: Shell, Pattern: "node *"}, {Tool: Shell, Pattern: "true"}, {Tool: Shell, Pattern: "sudo ls"},
		{Tool: Shell, Pattern: "deno eval *"}, {Tool: Shell, Pattern: "pwsh *"}, {Tool: Shell, Pattern: "python3.12 *"}}
	for _, command := range []string{"bash ./install.sh", "node server.js", "true && bash x", "sudo ls", "pwsh a.ps1", "python3.12 a.py"} {
		if got := judge(t, shell(command), rules...); got.Rule == nil {
			t.Errorf("%q: got %s, want it allowed", command, choices(got))
		}
	}
	for _, command := range []string{
		"bash -ec 'rm x'", "bash -c 'rm -rf x' extra", "node -e 'x()'", "node -p 'x()'", "node --eval=x",
		"true && bash -c 'rm -rf x' extra", "sudo ls -la",
		"deno eval 'x()'", "pwsh -Command 'rm x'", "pwsh -C 'rm x'", "python3.12 -c 'x()'",
	} {
		if got := judge(t, shell(command), rules...); got.Rule != nil {
			t.Errorf("%q: allowed by %+v, want a card", command, *got.Rule)
		}
	}
}

func TestARustPanicComesBackAsAnErrorAndTheJudgeKeepsWorking(t *testing.T) {
	_, err := judgeFrame([]byte{5, 0, 0, 0, 'a'})
	message, raised := strings.CutPrefix(fmt.Sprint(err), "Rust panicked in a linked call: ")
	if !raised || message == "" {
		t.Fatalf("a truncated frame returned %v, want the Rust panic as an error", err)
	}
	if got := judge(t, shell("ls"), Rule{Tool: Shell, Pattern: "ls"}); got.Rule == nil {
		t.Fatalf("Judge after a panic = %+v, want ls allowed", got)
	}
}

// OpenCode v2.4.5, packages/core/src/shell/parse.ts: TWO_WORD, THREE_WORD and THREE_PAIR.
var (
	openCodeTwoWord = strings.Fields(`bazel brew bun cargo cdk cf cmake composer consul crictl deno docker eksctl
		firebase flyctl git go gradle helm heroku hugo ip kind kubectl kustomize make mc minikube mongosh mysql mvn ng npm
		npx nvm nx openssl pip pipenv pnpm poetry podman psql pulumi python pyenv rake rbenv redis-cli rustup serverless
		skaffold sls sst swift systemctl terraform tmux turbo ufw vault vercel volta wp yarn`)
	openCodeThreeWord = strings.Fields(`aws az doctl gcloud gh sfdx`)
	openCodeThreePair = []string{"bun run", "bun x", "cargo add", "cargo run", "consul kv", "deno task", "docker builder",
		"docker compose", "docker container", "docker image", "docker network", "docker volume", "eksctl create",
		"git config", "git remote", "git stash", "ip addr", "ip link", "ip netns", "ip route", "kind create",
		"kubectl kustomize", "kubectl rollout", "mc admin", "npm exec", "npm init", "npm run", "npm view", "openssl req",
		"openssl x509", "pnpm dlx", "pnpm exec", "pnpm run", "podman container", "podman image", "pulumi stack",
		"terraform workspace", "vault auth", "vault kv", "yarn dlx", "yarn run"}
)

func TestThePickIsThePatternOpenCodeSaves(t *testing.T) {
	saves := map[string]string{
		"ls -la src":    "ls *",
		"rm -rf build":  "rm *",
		"git":           "git *",
		"gh pr":         "gh pr *",
		"git status":    "git status *",
		"cargo build x": "cargo build *",
	}
	for _, program := range openCodeTwoWord {
		saves[program+" one two three"] = program + " one *"
	}
	for _, program := range openCodeThreeWord {
		saves[program+" one two three"] = program + " one two *"
	}
	for _, pair := range openCodeThreePair {
		saves[pair+" one two"] = pair + " one *"
	}
	for command, save := range saves {
		got := judge(t, shell(command))
		if len(got.Choices) == 0 || fmt.Sprint(patterns(got)[got.Pick]) != fmt.Sprint([]string{save}) {
			t.Errorf("%q: pick %d of %s, want %q", command, got.Pick, choices(got), save)
		}
	}
}

func TestChoicesRunFromTheExactCommandToItsFirstWord(t *testing.T) {
	for call, want := range map[Call]Verdict{
		shell("git status -s"):            {Commands: [][]string{{"git", "status", "-s"}}, Choices: [][]int{{0}, {3}, {2}, {1}}, Pick: 2},
		shell("ls && echo 'a b'"):         {Commands: [][]string{{"ls"}, {"echo", "'a b'"}}, Choices: [][]int{{0, 0}, {0, 2}, {1, 1}}, Pick: 2},
		{Tool: Fetch, URL: "https://h/x"}: {Commands: [][]string{{"https://h"}}, Choices: [][]int{{0}}},
		{Tool: "Write"}:                   {Commands: [][]string{{}}, Choices: [][]int{{0}}},
	} {
		if got := judge(t, call); fmt.Sprint(got) != fmt.Sprint(want) {
			t.Errorf("%+v: got %+v, want %+v", call, got, want)
		}
	}
	type ladder struct {
		Choices [][]string
		Pick    int
	}
	for command, want := range map[string]ladder{
		"ls": {Choices: [][]string{{"ls"}, {"ls *"}}, Pick: 1},
		"git push origin main": {Choices: [][]string{
			{"git push origin main"}, {"git push origin main *"}, {"git push origin *"}, {"git push *"}, {"git *"},
		}, Pick: 3},
		`git commit -m "it's fixed"`: {Choices: [][]string{
			{`git commit -m 'it'\''s fixed'`}, {`git commit -m 'it'\''s fixed' *`}, {"git commit -m *"}, {"git commit *"}, {"git *"},
		}, Pick: 3},
		"git push origin main && npm run build": {Choices: [][]string{
			{"git push origin main", "npm run build"},
			{"git push origin main *", "npm run build"},
			{"git push origin *", "npm run build"},
			{"git push *", "npm run build *"},
			{"git *", "npm run *"},
			{"git *", "npm *"},
		}, Pick: 3},
		"ls a && ls b": {Choices: [][]string{{"ls a", "ls b"}, {"ls a *", "ls b *"}, {"ls *"}}, Pick: 2},
		"ls a; ls a":   {Choices: [][]string{{"ls a"}, {"ls a *"}, {"ls *"}}, Pick: 2},
	} {
		got := judge(t, shell(command))
		if choices(got) != fmt.Sprintf("%q", want.Choices) || got.Pick != want.Pick {
			t.Errorf("%q: got %s pick %d, want %q pick %d", command, choices(got), got.Pick, want.Choices, want.Pick)
		}
	}
}

func TestAProgramThatRunsItsArgumentsGetsOnlyTheExactPattern(t *testing.T) {
	for command, exact := range map[string]string{
		"bash -c ls x":               "bash -c ls x",
		"sh -c ls x":                 "sh -c ls x",
		"zsh -lc ls x":               "zsh -lc ls x",
		"/bin/bash -c ls x":          "/bin/bash -c ls x",
		"env FOO=1 ls":               "env FOO=1 ls",
		"sudo rm -rf build":          "sudo rm -rf build",
		"/usr/bin/sudo ls":           "/usr/bin/sudo ls",
		"xargs rm":                   "xargs rm",
		"eval ls":                    "eval ls",
		"exec ls":                    "exec ls",
		"nohup ls":                   "nohup ls",
		"timeout 5 ls":               "timeout 5 ls",
		"nice ls":                    "nice ls",
		"watch ls":                   "watch ls",
		"ssh host ls":                "ssh host ls",
		"python -c 'print(1)'":       "python -c 'print(1)'",
		"python3 -c pass":            "python3 -c pass",
		"node -e 'go()'":             "node -e 'go()'",
		"perl -ne 'print'":           "perl -ne print",
		"ruby -e 'p 1'":              "ruby -e 'p 1'",
		"perl -E x":                  "perl -E x",
		"python -cprint":             "python -cprint",
		"bash --command ls":          "bash --command ls",
		"node --eval=x":              "node --eval=x",
		"node -p x":                  "node -p x",
		"php -r x":                   "php -r x",
		"Rscript -e x":               "Rscript -e x",
		"php --run x":                "php --run x",
		"php -R x":                   "php -R x",
		"php --process-code x":       "php --process-code x",
		"bash +c ls":                 "bash +c ls",
		"fish -C ls x.fish":          "fish -C ls x.fish",
		"fish --comm ls":             "fish --comm ls",
		"fish --init ls":             "fish --init ls",
		"perl '-MA;x' f":             "perl '-MA;x' f",
		"deno eval x":                "deno eval x",
		"deno --quiet eval x":        "deno --quiet eval x",
		"bun exec ls":                "bun exec ls",
		"bun run data:,x":            "bun run data:,x",
		"node --import data:,x a.js": "node --import data:,x a.js",
		"node --import=DATA:,x a.js": "node --import=DATA:,x a.js",
		"python -m timeit x":         "python -m timeit x",
		"python3.12 -c x":            "python3.12 -c x",
		"python3.13t -c x":           "python3.13t -c x",
		"/opt/bin/ruby3.3 -e x":      "/opt/bin/ruby3.3 -e x",
		"bash-5.2 -c ls x":           "bash-5.2 -c ls x",
		"lua5.4 -e x":                "lua5.4 -e x",
		"Python3 -c x":               "Python3 -c x",
		"pwsh -Command ls":           "pwsh -Command ls",
		"pwsh -NoLogo -C ls":         "pwsh -NoLogo -C ls",
		"pwsh --comm ls":             "pwsh --comm ls",
		"pwsh /command ls":           "pwsh /command ls",
		"pwsh -CWA ls x":             "pwsh -CWA ls x",
		"pwsh -enc bHM=":             "pwsh -enc bHM=",
	} {
		got := judge(t, shell(command))
		if want := fmt.Sprintf("%q", [][]string{{exact}}); choices(got) != want || got.Pick != 0 {
			t.Errorf("%q: got %s pick %d, want only %s", command, choices(got), got.Pick, want)
		}
	}
	got := judge(t, shell("ls && sudo ls"))
	if want := fmt.Sprintf("%q", [][]string{{"ls", "sudo ls"}, {"ls *", "sudo ls"}}); choices(got) != want || got.Pick != 1 {
		t.Errorf("ls && sudo ls: got %s pick %d, want %s pick 1", choices(got), got.Pick, want)
	}
	for command, pick := range map[string]string{
		"python script.py":   "python script.py *",
		"node server.js":     "node *",
		"bash ./install.sh":  "bash *",
		"python3.12 a.py":    "python3.12 *",
		"deno run a.ts":      "deno run *",
		"bun run build":      "bun run build *",
		"pwsh -File a.ps1":   "pwsh *",
		"pwsh /opt/ci/a.ps1": "pwsh *",
	} {
		got := judge(t, shell(command))
		if fmt.Sprint(patterns(got)[got.Pick]) != fmt.Sprint([]string{pick}) {
			t.Errorf("%q: pick %d of %s, want %q", command, got.Pick, choices(got), pick)
		}
	}
}
