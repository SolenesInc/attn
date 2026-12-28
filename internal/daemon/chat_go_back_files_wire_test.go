package daemon_test

import (
	"io/fs"
	"maps"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"testing"

	"github.com/google/uuid"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

// checkoutFolder is a real checkout that a chat works in.
type checkoutFolder struct {
	t   *testing.T
	dir string
}

func newCheckoutFolder(t *testing.T, dir string) checkoutFolder {
	t.Helper()
	gitRepo(t, dir)
	c := checkoutFolder{t: t, dir: dir}
	c.git("config", "user.name", "attn")
	c.git("config", "user.email", "attn@example.invalid")
	c.write(".gitignore", "build/\n")
	c.write("a", "a\n")
	c.write("lib/b", "b\n")
	c.write("run.sh", "#!/bin/sh\n")
	c.git("add", "-A")
	c.git("commit", "-qm", "files")
	c.write("build/out", "built\n")
	return c
}

func (c checkoutFolder) git(args ...string) string {
	c.t.Helper()
	cmd := exec.Command("git", append([]string{"-c", "protocol.file.allow=always"}, args...)...)
	cmd.Dir = c.dir
	out, err := cmd.CombinedOutput()
	if err != nil && args[0] != "merge" {
		c.t.Fatalf("git %s: %v: %s", strings.Join(args, " "), err, out)
	}
	return string(out)
}

func (c checkoutFolder) path(name string) string { return filepath.Join(c.dir, name) }

func (c checkoutFolder) must(err error) {
	c.t.Helper()
	if err != nil {
		c.t.Fatal(err)
	}
}

func (c checkoutFolder) write(name, text string) {
	c.t.Helper()
	c.must(os.MkdirAll(filepath.Dir(c.path(name)), 0o755))
	c.must(os.WriteFile(c.path(name), []byte(text), 0o644))
}

func (c checkoutFolder) remove(name string) {
	c.t.Helper()
	c.must(os.RemoveAll(c.path(name)))
}

// files are the content and the mode of every file outside git's own folder.
func (c checkoutFolder) files() map[string]string {
	c.t.Helper()
	found := map[string]string{}
	c.must(filepath.WalkDir(c.dir, func(path string, entry fs.DirEntry, err error) error {
		if err != nil {
			return err
		}
		if entry.Name() == ".git" {
			if entry.IsDir() {
				return filepath.SkipDir
			}
			return nil
		}
		if entry.IsDir() {
			return nil
		}
		info, err := entry.Info()
		if err != nil {
			return err
		}
		name, _ := filepath.Rel(c.dir, path)
		if info.Mode()&fs.ModeSymlink != 0 {
			to, err := os.Readlink(path)
			found[name] = "to " + to
			return err
		}
		text, err := os.ReadFile(path)
		found[name] = info.Mode().String() + " " + string(text)
		return err
	}))
	return found
}

// history is what git holds that a branch must not touch: the branch, its commits, the staging, a merge and submodules.
func (c checkoutFolder) history() string {
	c.t.Helper()
	merge, _ := os.ReadFile(c.path(".git/MERGE_HEAD"))
	return c.git("symbolic-ref", "HEAD") + c.git("for-each-ref", "refs/heads") + c.git("ls-files", "--stage") + c.git("submodule", "status") + string(merge)
}

func (c checkoutFolder) requireFiles(when string, want map[string]string) {
	c.t.Helper()
	if got := c.files(); !maps.Equal(got, want) {
		for name := range got {
			if got[name] == want[name] {
				delete(got, name)
				delete(want, name)
			}
		}
		c.t.Fatalf("%s the files that differ are %.2000q, want %.2000q", when, got, want)
	}
}

func (c checkoutFolder) requireHistory(when, want string) {
	c.t.Helper()
	if got := c.history(); got != want {
		c.t.Fatalf("%s git holds %q, want %q", when, got, want)
	}
}

func chatInACheckout(t *testing.T) (*world, *goingBack, checkoutFolder) {
	t.Helper()
	w := newWorld(t, fakeagent.Claude)
	app := w.App()
	folder := newCheckoutFolder(t, w.Path("shop"))
	return w, newGoingBack(t, w, app, claudeChatFake().idle(t, w, app)), folder
}

func (g *goingBack) requireNoFiles(what string, place int, why string) {
	g.t.Helper()
	request := uuid.NewString()
	page, failure := testworld.ChatPage(g.app, request, protocol.ChatPointFilesMessage{Cmd: protocol.CmdChatPointFiles, RequestID: request, SessionID: g.session, Place: &place})
	if failure != why {
		g.t.Fatalf("%s answered %s %q, want it refused with %q", what, page, failure, why)
	}
}

func requireRefused(t *testing.T, what string, r protocol.ChatResultMessage, why string) {
	t.Helper()
	if r.Success || testworld.Refusal(r) != why {
		t.Fatalf("%s answered %+v, want it refused with %q", what, r, why)
	}
}

// withFiles goes on from the message that says words, with the files of there, and returns what Claude read.
func (g *goingBack) withFiles(words, next, answer string) string {
	g.t.Helper()
	branch := g.from(words, next)
	branch.RestoreFiles = new(true)
	mark := len(g.app.Log())
	requireTalked(g.t, "a branch with the files", g.send(branch))
	task := g.w.HeadlessTask()
	task.Answer(answer)
	turnEnded(g.app, string(g.session), mark)
	return task.Prompt
}

func (g *goingBack) requireRestored(words string, changes int) {
	g.t.Helper()
	if row := g.find(words); row.Restored == nil || row.Restored.Changes != changes {
		g.t.Fatalf("the message that took the files back is %+v, want it to say that %d changed", row, changes)
	}
}

// tooBigToKeep is over the 16 MiB that attn keeps of one untracked file.
var tooBigToKeep = strings.Repeat("0123456789abcdef", 1<<20+1)

const sharedFolder = "another agent works in this folder"

func TestFilesGoBackToAMessageAndReturnWithTheBranchThatWasLeft(t *testing.T) {
	for _, c := range []struct {
		name    string
		before  func(checkoutFolder)
		agent   func(checkoutFolder)
		changes int
		// stays are the paths that a branch leaves as the agent made them, and leftOut how many of them it says so of.
		stays   []string
		leftOut int
	}{
		{
			name: "changed, new, removed and committed files",
			before: func(c checkoutFolder) {
				c.write("staged", "staged\n")
				c.git("add", "staged")
				c.write("staged", "staged, then changed\n")
				c.write("untracked/mine", "mine\n")
				c.write("a", "a, not committed\n")
			},
			agent: func(c checkoutFolder) {
				c.write("a", "a, by the agent\n")
				c.write("new/file", "new\n")
				c.write("ünï \"quoted\"\n", "an odd name\n")
				c.must(os.Symlink("a", c.path("link")))
				c.remove("untracked")
				c.git("add", "-A")
				c.git("commit", "-qm", "the agent's")
				c.write("build/out", "built again\n")
				c.write("staged", "staged later\n")
				c.git("add", "staged")
			},
			changes: 6,
			stays:   []string{"build/out"},
		},
		{
			name:   "a renamed file",
			before: func(checkoutFolder) {},
			agent: func(c checkoutFolder) {
				c.must(os.Rename(c.path("lib/b"), c.path("lib/renamed")))
			},
			changes: 2,
		},
		{
			name: "a file that became a folder, and folders that became a file and a link",
			before: func(c checkoutFolder) {
				c.write("docs/c", "c\n")
				c.write("elsewhere/c", "not the one of docs\n")
			},
			agent: func(c checkoutFolder) {
				c.remove("a")
				c.write("a/inside", "inside\n")
				c.remove("lib")
				c.write("lib", "a file\n")
				c.remove("docs")
				c.must(os.Symlink("elsewhere", c.path("docs")))
			},
			changes: 6,
		},
		{
			name:   "a changed file mode",
			before: func(checkoutFolder) {},
			agent: func(c checkoutFolder) {
				c.must(os.Chmod(c.path("run.sh"), 0o755))
			},
			changes: 1,
		},
		{
			name: "a merge in progress",
			before: func(c checkoutFolder) {
				c.git("checkout", "-qb", "theirs")
				c.write("a", "theirs\n")
				c.remove("lib/b")
				c.git("commit", "-qam", "theirs")
				c.git("checkout", "-q", "main")
				c.write("a", "ours\n")
				c.write("lib/b", "ours\n")
				c.git("commit", "-qam", "ours")
				c.git("merge", "theirs")
			},
			agent: func(c checkoutFolder) {
				c.write("a", "resolved\n")
				c.remove("lib/b")
				c.git("add", "-A")
			},
			changes: 2,
		},
		{
			name: "a submodule and a repository inside",
			before: func(c checkoutFolder) {
				library := checkoutFolder{t: c.t, dir: c.t.TempDir()}
				gitRepo(c.t, library.dir)
				c.git("submodule", "--quiet", "add", library.dir, "sub")
				c.git("commit", "-qm", "a submodule")
			},
			agent: func(c checkoutFolder) {
				sub := checkoutFolder{t: c.t, dir: c.path("sub")}
				sub.git("-c", "user.name=attn", "-c", "user.email=attn@example.invalid", "commit", "-q", "--allow-empty", "-m", "in the submodule")
				c.write("sub/work", "work\n")
				c.must(os.Mkdir(c.path("nested"), 0o755))
				gitRepo(c.t, c.path("nested"))
				c.write("nested/file", "nested\n")
				c.write("a", "a, by the agent\n")
			},
			changes: 1,
			stays:   []string{"sub/work", "nested/file", "nested/web/index.html"},
			leftOut: 2,
		},
		{
			name: "a tracked file in an ignored folder",
			before: func(c checkoutFolder) {
				c.git("add", "-f", "build/out")
				c.git("commit", "-qm", "tracked, though ignored")
			},
			agent:   func(c checkoutFolder) { c.write("build/out", "built again\n") },
			changes: 1,
		},
		{
			name: "what no copy holds",
			before: func(c checkoutFolder) {
				c.write("big", tooBigToKeep)
				c.write("secret", "was ignored\n")
				c.write(".gitignore", "build/\n*.log\nsecret\n")
			},
			agent: func(c checkoutFolder) {
				c.write(".gitignore", "build/\n*.log\n")
				c.write("big", "small now\n")
				c.write("huge", tooBigToKeep)
				c.remove("a")
				c.write("a/x.log", "ignored, in the way\n")
			},
			changes: 1,
			stays:   []string{"big", "huge", "secret", "a", "a/x.log"},
			leftOut: 4,
		},
	} {
		t.Run(c.name, func(t *testing.T) {
			_, g, folder := chatInACheckout(t)
			g.says(protocol.ChatSendMessage{Text: "first"}, "one")
			c.before(folder)
			then := folder.files()
			g.says(protocol.ChatSendMessage{Text: "second"}, "two")
			c.agent(folder)
			now, history := folder.files(), folder.history()

			for _, name := range c.stays {
				if delete(then, name); now[name] != "" {
					then[name] = now[name]
				}
			}
			files := g.filesOf(new(g.place("first")), nil)
			if files.Changes != c.changes || files.LeftOut != c.leftOut {
				t.Fatalf("what the files would do is %+v, want %d to change and %d left out", files, c.changes, c.leftOut)
			}
			folder.requireFiles("after only asking", now)

			read := g.withFiles("first", "another way", "three")
			folder.requireFiles("on the new branch", then)
			folder.requireHistory("on the new branch", history)
			if !strings.Contains(read, "The files went back too") || !strings.HasSuffix(read, "another way") {
				t.Fatalf("on the new branch Claude read %q, want it told that the files went back, then the words", read)
			}
			g.requireRestored("another way", c.changes)

			g.withFiles("second", "and now?", "four")
			folder.requireFiles("on the branch that was left", now)
			folder.requireHistory("on the branch that was left", history)
			g.requireRestored("and now?", c.changes)
			g.withFiles("another way", "on we go", "five")
			folder.requireFiles("on the other branch again", then)
		})
	}
}

func TestFilesThatCannotAllGoBackStayAsTheyAreAndTheWordsReturn(t *testing.T) {
	// The filter fails after git removed the file that it is to write, as a full disk does.
	failing := func(leaves string) func(checkoutFolder) func() {
		return func(c checkoutFolder) func() {
			c.git("config", "filter.picky.smudge", "f() { text=$(cat); if test \"$text\" = b; then "+leaves+" exit 1; fi; echo \"$text\"; }; f")
			return func() { c.git("config", "filter.picky.smudge", "cat") }
		}
	}
	for _, c := range []struct {
		name string
		stop func(checkoutFolder) (allow func())
		says string
		left string
	}{
		{
			name: "a folder that cannot be written",
			stop: func(c checkoutFolder) func() {
				c.must(os.Chmod(c.path("lib"), 0o555))
				return func() { _ = os.Chmod(c.path("lib"), 0o755) }
			},
			says: "the files are as they were",
			left: "b, by the agent\n",
		},
		{
			name: "a file that git removed and could not write",
			stop: failing(""),
			says: "the files are as they were",
			left: "b, by the agent\n",
		},
		{
			name: "a file that git wrote a part of",
			stop: failing("echo half > lib/b;"),
			says: "could not put back lib/b",
			left: "half\n",
		},
	} {
		t.Run(c.name, func(t *testing.T) {
			_, g, folder := chatInACheckout(t)
			folder.write(".gitattributes", "lib/b filter=picky\n")
			folder.git("config", "filter.picky.clean", "cat")
			folder.git("config", "filter.picky.required", "true")
			g.says(protocol.ChatSendMessage{Text: "first"}, "one")
			g.says(protocol.ChatSendMessage{Text: "second"}, "two")
			folder.write("a", "a, by the agent\n")
			folder.write("lib/b", "b, by the agent\n")
			now, rows := folder.files(), backTexts(g.rows())
			t.Cleanup(c.stop(folder))

			screen := watchChat(t, g.app, string(g.session), "screen-1", nil)
			branch := g.from("first", "another way")
			branch.RequestID, branch.RestoreFiles = "back-1", new(true)
			requireTalked(t, "a branch with the files", g.send(branch))
			stayed := screen.awaitRow(func(r chatRow) bool { return r.RequestID == "back-1" })
			if stayed.Event != "interrupted" || !strings.Contains(stayed.Text, c.says) || len(stayed.Withdrawn) != 1 || stayed.Withdrawn[0].Text != "another way" {
				t.Fatalf("a restore that failed halfway shows as %+v, want the words back and %q", stayed, c.says)
			}
			now["lib/b"] = "-rw-r--r-- " + c.left
			folder.requireFiles("after a restore that failed halfway", now)
			if got := backTexts(g.rows()); !strings.HasPrefix(got, rows) {
				t.Fatalf("after a restore that failed halfway the rows are %q, want the turns of %q", got, rows)
			}
		})
	}
}

func TestAChatStaysInItsFolderWhenEveryFileInItGoesBack(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app := w.App()
	folder := newCheckoutFolder(t, w.Path("whole"))
	folder.must(os.MkdirAll(folder.path("tools/new"), 0o755))
	turnChatsOn(t, app, fakeagent.Claude)
	session := w.Spawn(app, fakeagent.Claude, folder.path("tools/new"), inChat)
	testworld.AwaitSession(app, session, func(x protocol.Session) bool { return x.State == protocol.SessionStateIdle })
	g := newGoingBack(t, w, app, session)
	g.says(protocol.ChatSendMessage{Text: "first"}, "one")
	then := folder.files()
	g.says(protocol.ChatSendMessage{Text: "second"}, "two")
	folder.write("tools/new/tool", "by the agent\n")
	now := folder.files()

	g.withFiles("first", "another way", "three")
	folder.requireFiles("on the new branch", then)
	g.withFiles("second", "and now?", "four")
	folder.requireFiles("on the branch that was left", now)
}

func TestFilesDoNotGoBackInAFolderThatAnotherAgentUses(t *testing.T) {
	w, g, folder := chatInACheckout(t)
	g.says(protocol.ChatSendMessage{Text: "first"}, "one")
	g.says(protocol.ChatSendMessage{Text: "second"}, "two")
	folder.write("a", "a, by the agent\n")
	now := folder.files()
	first, second := g.place("first"), g.place("second")
	if files := g.filesOf(&first, nil); files.Changes != 1 {
		t.Fatalf("asking for the files alone in the folder answered %+v, want 1 change", files)
	}

	if err := w.InjectSession("other", "other", folder.path("lib"), "claude"); err != nil {
		t.Fatal(err)
	}
	rows := backTexts(g.rows())
	branch := protocol.ChatSendMessage{Text: "another way", Place: &first, RestoreFiles: new(true)}
	requireRefused(t, "a branch with the files after a second agent came", g.send(branch), sharedFolder)
	g.requireNoFiles("asking beside a second agent", first, sharedFolder)
	folder.requireFiles("after the refusals", now)
	requireRows(t, "after the refusals", g.rows(), rows)

	g.says(protocol.ChatSendMessage{Text: "third"}, "three")
	closeSession(t, w.Client(), "other", "done")
	testworld.Await(g.app, protocol.EventSessionUnregistered, func(e protocol.WebSocketEvent) bool {
		return e.Session != nil && e.Session.ID == "other"
	})
	g.requireNoFiles("asking for the files of a message that the chat moved on from beside a second agent", second, "attn kept no copy of the files at that message")
	g.withFiles("first", "another way", "four")
	if got := folder.files()["a"]; !strings.HasSuffix(got, " a\n") {
		t.Fatalf("alone again, file a is %q on the new branch, want it as at the first message", got)
	}
}

func TestABranchWithoutTheFilesLeavesThemAndNamesThemToTheAgent(t *testing.T) {
	_, g, folder := chatInACheckout(t)
	g.says(protocol.ChatSendMessage{Text: "first"}, "one")
	g.says(protocol.ChatSendMessage{Text: "second"}, "two")
	folder.write("a", "a, by the agent\n")
	folder.write("lib/b", "b\nand more\nand more\n")
	now := folder.files()
	branch := g.from("first", "another way")
	mark := len(g.app.Log())
	requireTalked(t, "a branch", g.send(branch))
	task := g.w.HeadlessTask()
	want := "The user goes on from an earlier point of this chat. The files did not go back: these are not as they were at that point: a, lib/b\n\nanother way"
	if task.Prompt != want {
		t.Fatalf("on a branch without the files Claude read %q, want %q", task.Prompt, want)
	}
	task.Answer("three")
	turnEnded(g.app, string(g.session), mark)
	folder.requireFiles("on a branch without them", now)
	if row := g.find("another way"); row.Restored != nil {
		t.Fatalf("the message that began the branch is %+v, want it to say nothing of files", row)
	}
	g.says(protocol.ChatSendMessage{Text: "go on"}, "four")
}

func TestFilesGoBackInTheChatsOfAgentsThatSpeakACP(t *testing.T) {
	for _, h := range []fakeagent.Harness{fakeagent.Codex, fakeagent.OpenCode, fakeagent.Pi} {
		t.Run(string(h), func(t *testing.T) {
			w, g := acpChatThatGoesBack(t, h)
			folder := newCheckoutFolder(t, w.Path("shop"))
			g.acpReads(w, protocol.ChatSendMessage{Text: "first"})
			then := folder.files()
			g.acpReads(w, protocol.ChatSendMessage{Text: "second"})
			folder.write("a", "a, by the agent\n")
			folder.write("new", "new\n")
			now := folder.files()

			branch := g.from("first", "another way")
			branch.RestoreFiles, branch.Note = new(true), new("a and new were tried")
			read := g.acpReads(w, branch)
			requireACPRead(t, "on the new branch", read, "another way", "user: first", "assistant: you said: first")
			_, afterSummary, summarized := strings.Cut(read.Text, "a and new were tried")
			if !summarized || !strings.Contains(afterSummary, "The files went back too: these changed after that point and are now as they were there: a, new") {
				t.Fatalf("on a branch with a summary and the files the agent read %q, want the summary, then the files by name", read.Text)
			}
			folder.requireFiles("on the new branch", then)
			g.requireRestored("another way", 2)
			if h == fakeagent.Codex {
				return
			}
			left := g.from("second", "and now?")
			left.RestoreFiles = new(true)
			g.acpReads(w, left)
			folder.requireFiles("on the branch that was left", now)
		})
	}
}

func TestFilesReturnWhenTheAgentRefusesToBranch(t *testing.T) {
	for _, h := range []fakeagent.Harness{fakeagent.Codex, fakeagent.OpenCode, fakeagent.Pi} {
		t.Run(string(h), func(t *testing.T) {
			w, g := acpChatThatGoesBack(t, h)
			folder := newCheckoutFolder(t, w.Path("shop"))
			for _, words := range []string{"first", "second", "lose"} {
				g.acpReads(w, protocol.ChatSendMessage{Text: words})
			}
			folder.write("a", "a, by the agent\n")
			folder.write("new", "new\n")
			now := folder.files()
			screen := watchChat(t, g.app, string(g.session), "screen-1", nil)
			branch := g.from("first", "another way")
			branch.RequestID, branch.RestoreFiles = "back-1", new(true)
			requireTalked(t, "a branch with the files", g.send(branch))
			stayed := screen.awaitRow(func(r chatRow) bool { return r.RequestID == "back-1" })
			if !strings.HasPrefix(stayed.Text, "The chat did not go on from there: ") || len(stayed.Withdrawn) != 1 || stayed.Withdrawn[0].Text != "another way" {
				t.Fatalf("the refused branch shows as %+v, want a notice that says why and returns the words", stayed)
			}
			folder.requireFiles("after the refused branch", now)
		})
	}
}

func TestAClosedChatLeavesNothingInItsRepository(t *testing.T) {
	w, g, folder := chatInACheckout(t)
	g.says(protocol.ChatSendMessage{Text: "first"}, "one")
	g.says(protocol.ChatSendMessage{Text: "second"}, "two")
	if refs := folder.git("for-each-ref", "refs/attn"); !strings.Contains(refs, string(g.session)) {
		t.Fatalf("the refs of an open chat are %q, want its files kept", refs)
	}
	gone := w.PauseAt(pausepoint.ChatAgentEndHandled)
	closeSession(t, w.Client(), string(g.session), "done")
	gone.Await()
	if refs := folder.git("for-each-ref", "refs/attn"); refs != "" {
		t.Fatalf("after the chat closed its repository still holds %q", refs)
	}
}
