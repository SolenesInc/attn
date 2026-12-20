//go:build (darwin && arm64) || (linux && amd64) || (linux && arm64)

package approvaljudge

import (
	"fmt"
	"testing"
)

func TestTheReaderReadsOnlyLiteralCommandsAndCallsTheRestUnreadable(t *testing.T) {
	unreadable := []string{"unreadable"}
	for _, tc := range []struct {
		command  string
		commands []string
	}{
		{"ls -1", []string{"ls -1"}},
		{"ls && pwd; echo 'hi there' | wc -l", []string{"ls", "pwd", "echo 'hi there'", "wc -l"}},
		{"make || make clean", []string{"make", "make clean"}},
		{"git status\ngit diff", []string{"git status", "git diff"}},
		{"echo hi & echo bye", unreadable},
		{"ls &&", unreadable},
		{"&& ls", unreadable},
		{"ls ;; pwd", unreadable},
		{"ls | | wc", unreadable},
		{"", unreadable},
		{"# only a comment", unreadable},
		{"ls # and a comment", unreadable},

		{`echo "hello world"`, []string{"echo 'hello world'"}},
		{`echo "/usr"'/'"local"/bin`, []string{"echo /usr/local/bin"}},
		{`rg -n "foo" -g"*.py"`, []string{"rg -n foo '-g*.py'"}},
		{`git commit -m "it's fixed"`, []string{`git commit -m 'it'\''s fixed'`}},
		{"git commit -m \"line1\nline2\"", []string{"git commit -m 'line1\nline2'"}},
		{`echo "~HOME" 'HEAD~1' "=sh" '*?[]'`, []string{`echo '~HOME' 'HEAD~1' '=sh' '*?[]'`}},
		{"echo 123 456", []string{"echo 123 456"}},
		{`echo "naïve ✓" ''`, []string{`echo 'naïve ✓' ''`}},
		{"docker run \\\n  --rm img", []string{"docker run --rm img"}},
		{"git status\\\nfoo", unreadable},
		{"./scripts/test\\\n-evil a", unreadable},
		{"./scripts/test\\\t-evil a", unreadable},
		{"\\ ls", unreadable},
		{"\\\tls", unreadable},
		{"ls \\\tx", unreadable},
		{"ls \\ x", unreadable},
		{"ls 'a'\\ 'b'", unreadable},
		{"ls && \\ ls", unreadable},
		{"ls\n\\\n rm -rf x", unreadable},
		{"ls\n\\\n\trm -rf x", unreadable},
		{"\xef\xbb\xbf./scripts/test a", unreadable},
		{"\xef\xbb\xbf", unreadable},
		{"\xef\xbb\xbf\n./scripts/test a", unreadable},
		{"ls \\\n -l", []string{"ls -l"}},
		{"ls \\\n\\\n -l", []string{"ls -l"}},
		{"ls\vfoo", unreadable},
		{"ls\ffoo", unreadable},
		{"rm -rf build\r", unreadable},
		{"echo ?", unreadable},
		{"echo a^b", unreadable},
		{"ls [a]", unreadable},
		{"echo =sh", unreadable},
		{`echo "a\"b"`, unreadable},
		{`echo "a\\b"`, unreadable},
		{"echo \"a\\`b\"", unreadable},
		{"echo \"a\\\nb\"", unreadable},
		{`echo "$HOME"`, unreadable},
		{`echo "hi ${USER}"`, unreadable},
		{`echo "\$HOME"`, unreadable},
		{`echo $'a\tb'`, unreadable},
		{`find . -de\lete`, unreadable},
		{`echo 'it'\''s'`, unreadable},

		{"echo $(pwd)", unreadable},
		{`rg -g"$(pwd)" pattern`, unreadable},
		{"echo `pwd`", unreadable},
		{"diff <(ls a) <(ls b)", unreadable},
		{"tee >(wc -l)", unreadable},

		{"ls > out.txt", unreadable},
		{"ls >> log", unreadable},
		{"ls 2>&1", unreadable},
		{"cat < in.txt", unreadable},
		{"ls &> /dev/null", unreadable},
		{"cat <<EOF\nhi\nEOF", unreadable},
		{"cat <<< hi", unreadable},

		{"(ls)", unreadable},
		{"ls || (pwd && echo hi)", unreadable},
		{"{ ls; }", unreadable},
		{"if true; then ls; fi", unreadable},
		{"for f in a b; do echo $f; done", unreadable},
		{"while true; do ls; done", unreadable},
		{"case x in a) ls;; esac", unreadable},
		{"[[ -f x ]] && ls", unreadable},
		{"! ls", unreadable},
		{"f() { ls; }; f", unreadable},
		{"function f { ls; }", unreadable},

		{"$CMD arg", unreadable},
		{"${CMD} arg", unreadable},
		{"FOO=bar ls", unreadable},
		{"export FOO=bar", unreadable},
		{"ls $DIR", unreadable},
		{"ls *.go", unreadable},
		{"echo ~", unreadable},
		{"cd ~/src", unreadable},
		{"echo HEAD~1", unreadable},
		{"find . -{delete,print}", unreadable},

		{"bash -lc 'git status && ls'", []string{"git status", "ls"}},
		{"/bin/zsh -lc 'npm test'", []string{"npm test"}},
		{"sh -c ls", []string{"ls"}},
		{`bash -lc "bash -c 'ls -la'"`, []string{"ls -la"}},
		{"bash -lc 'ls $(pwd)'", unreadable},
		{"bash -lc 'ls > out'", unreadable},
		{"bash -lc ls extra", []string{"bash -lc ls extra"}},
		{"bash script.sh", []string{"bash script.sh"}},
	} {
		got := judge(t, shell(tc.command))
		commands := unreadable
		if len(got.Choices) > 0 {
			commands = patterns(got)[0]
		}
		if fmt.Sprintf("%q", commands) != fmt.Sprintf("%q", tc.commands) {
			t.Errorf("%q: read %q, want %q", tc.command, commands, tc.commands)
		}
	}
}
