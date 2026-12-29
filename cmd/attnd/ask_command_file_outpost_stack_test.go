package main_test

import (
	"crypto/sha256"
	"fmt"
	"os"
	"path/filepath"
	"regexp"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/daemon"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

const fileBlocksAsk = `Record the sign-in.

~~~sh outpost:%[1]s shell=bash file=out/recording.bin
mkdir -p out && head -c 3145728 /dev/urandom > out/recording.bin
~~~

~~~sh outpost:%[1]s shell=bash file=missing.bin
true
~~~

~~~sh outpost:%[1]s shell=bash file=out/recording.bin
false
~~~

~~~sh outpost:%[1]s shell=bash file=too-big.bin
true
~~~

~~~sh outpost:%[1]s shell=bash file=pipe
mkfifo pipe
~~~

:::question
Did it record?
- [ ] Yes
- [ ] No
:::
`

func TestAFileABlockMakesOnAnOutpostReachesTheAskingAgentWithTheSameBytes(t *testing.T) {
	t.Parallel()
	home, outpost := testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude)), testworld.NewStack(t, testworld.WithoutAgentKit())
	for _, stack := range []*testworld.Stack{home, outpost} {
		stack.Vars = append(stack.Vars, "SHELL=/bin/bash")
	}
	pair := testworld.PrepareOutpostPair(t, home, outpost)
	pair.Start()
	enableAsks(t, pair.App)
	home.FireTimers(daemon.BracketedPasteGraceTimer)
	asker := home.Spawn(pair.App, fakeagent.Claude, home.Path("shop"))
	agent := home.Launched(asker)
	work, err := filepath.EvalSymlinks(t.TempDir())
	if err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(work, "too-big.bin"), nil, 0o644); err != nil {
		t.Fatal(err)
	}
	if err := os.Truncate(filepath.Join(work, "too-big.bin"), 65<<20); err != nil {
		t.Fatal(err)
	}
	asked := home.Run(testworld.Invocation{Args: []string{"ask"}, Session: asker, Stdin: fmt.Sprintf(fileBlocksAsk, work)})
	line := regexp.MustCompile(`^Asked (a-[0-9a-z]{6})`).FindStringSubmatch(asked.Stdout)
	if asked.Code != 0 || line == nil {
		t.Fatalf("attn ask exited %d with stdout %q and stderr %q", asked.Code, asked.Stdout, asked.Stderr)
	}
	told := func(block int) string {
		t.Helper()
		result, _, _ := home.RequestSpawn(pair.App, fakeagent.Harness(protocol.SessionAgentShell), home.Path("shop"), func(m *protocol.SpawnSessionMessage) {
			m.Cwd = ""
			m.Placement = &protocol.SessionPlacement{AskID: protocol.Ptr(line[1]), AskCommand: protocol.Ptr(block)}
		})
		if !result.Success {
			t.Fatalf("opening block %d: %s", block, protocol.Deref(result.Error))
		}
		agent.Prompted()
		inbox := home.Run(testworld.Invocation{Args: []string{"agent", "inbox"}, Session: asker})
		agent.Reply("read")
		if inbox.Code != 0 || !strings.Contains(inbox.Stdout, fmt.Sprintf("block %d of your ask", block)) {
			t.Fatalf("after block %d, attn agent inbox exited %d and printed %q", block, inbox.Code, inbox.Stdout)
		}
		return inbox.Stdout
	}

	notice := told(1)
	attachment := regexp.MustCompile(`attn agent attachment ([0-9a-f-]{36}) --out`).FindStringSubmatch(notice)
	if attachment == nil || !strings.Contains(notice, "attn carried out/recording.bin, the file the block makes, home") {
		t.Fatalf("the agent was told %q; want the carried file and how to save it", notice)
	}
	saved := home.Run(testworld.Invocation{Args: []string{"agent", "attachment", attachment[1], "--out", "recording.bin"}, Session: asker, Dir: home.Path("shop")})
	if saved.Code != 0 {
		t.Fatalf("attn agent attachment exited %d: %s", saved.Code, saved.Stderr)
	}
	made, err := os.ReadFile(filepath.Join(work, "out", "recording.bin"))
	if err != nil {
		t.Fatal(err)
	}
	got, err := os.ReadFile(filepath.Join(home.Path("shop"), "recording.bin"))
	if err != nil || sha256.Sum256(got) != sha256.Sum256(made) || len(made) != 3<<20 {
		t.Fatalf("the agent saved %d bytes (%v), the outpost made %d; want the same bytes", len(got), err, len(made))
	}

	for block, want := range map[int]string{
		2: "attn did not carry missing.bin, the file the block makes: there is no file at " + filepath.Join(work, "missing.bin") + " on outpost.",
		3: "attn did not carry out/recording.bin, the file the block makes: the line did not exit 0.",
		4: "attn did not carry too-big.bin, the file the block makes: it holds 65.0 MiB, and attn carries a file of at most 64 MiB.",
		5: "attn did not carry pipe, the file the block makes: " + filepath.Join(work, "pipe") + " on outpost is not a regular file.",
	} {
		if notice := told(block); !strings.Contains(notice, want) {
			t.Errorf("block %d told the agent %q; want %q", block, notice, want)
		}
	}
}
