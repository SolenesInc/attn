package daemon_test

import (
	"bytes"
	"os"
	"path/filepath"
	"regexp"
	"strconv"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

const lineFlood = `i=0
while [ ! -e "$1" ]; do
  printf 'L%06d.\n' $i
  i=$((i+1))
done
echo "flood-ended-after-$i-lines"
`

var (
	floodLine  = regexp.MustCompile(`L(\d+)\.`)
	floodEnded = regexp.MustCompile(`flood-ended-after-(\d+)-lines`)
)

func TestAClientAttachingMidFloodContinuesFromItsSnapshotWithoutAGapOrARepeat(t *testing.T) {
	w := newWorld(t)
	app := w.App()
	shell := w.Spawn(app, shellHarness, w.Path("shop"))
	terminal := w.Terminal(shell)
	flood := filepath.Join(w.Dir, "flood.sh")
	if err := fakeagent.WriteExecutable(flood, []byte(lineFlood), 0o755); err != nil {
		t.Fatal(err)
	}

	stop := filepath.Join(w.Dir, "stop-flood")
	app.TypeLine(shell, "sh "+flood+" "+stop)
	app.AwaitScreen(shell, "L000100.")
	type attached struct {
		peer   *testworld.Peer
		result protocol.AttachResultMessage
	}
	var clients []attached
	for range 12 {
		peer := transportPeer(w)
		clients = append(clients, attached{peer, kittyAttach(peer, terminal)})
	}
	if err := os.WriteFile(stop, nil, 0o644); err != nil {
		t.Fatal(err)
	}

	for i, client := range clients {
		client.result = floodAwaitEnd(t, client.peer, terminal, client.result)
		stream := []byte(floodSnapshot(t, client.result))
		for _, e := range client.peer.Received() {
			if e.Event == protocol.EventPtyOutput && protocol.Deref(e.ID) == terminal && protocol.Deref(e.Seq) > protocol.Deref(client.result.LastSeq) {
				stream = append(stream, transportDecodeOutput(t, e)...)
			}
		}
		ended := floodEnded.FindStringSubmatch(string(stream))
		if ended == nil {
			t.Fatalf("client %d never saw the flood end", i)
		}
		total, _ := strconv.Atoi(ended[1])
		matches := floodLine.FindAllStringSubmatch(string(stream), -1)
		if len(matches) == 0 {
			t.Errorf("client %d saw no flood lines", i)
			continue
		}
		previous, _ := strconv.Atoi(matches[0][1])
		for _, match := range matches[1:] {
			n, _ := strconv.Atoi(match[1])
			if n != previous+1 {
				t.Errorf("client %d attached at seq %d went from line %d to %d, want every line once in order", i, protocol.Deref(client.result.LastSeq), previous, n)
				break
			}
			previous = n
		}
		if previous != total-1 {
			t.Errorf("client %d stopped at line %d, want %d", i, previous, total-1)
		}
	}
	exitShells(app, shell)
}

func TestAClientAttachingAfterALineWiderThanTheTerminalSeesTheLineWhole(t *testing.T) {
	w := newWorld(t)
	app := w.App()
	shell := w.Spawn(app, shellHarness, w.Path("shop"))
	wide := "wide-" + strings.Repeat("0", 150) + "-end"
	app.TypeLine(shell, "printf 'wide-%0150d-end\\n' 0")
	app.AwaitScreen(shell, wide)

	late := w.App()
	late.AwaitScreen(shell, wide)
	exitShells(app, shell)
}

func floodSnapshot(t *testing.T, result protocol.AttachResultMessage) string {
	t.Helper()
	lines := restoredSnapshotLines(t, result)
	first, last := -1, -1
	for i, line := range lines {
		if first < 0 && floodLine.MatchString(line) {
			first = i
		}
		if line != "" {
			last = i
		}
	}
	if first < 0 {
		return lines[last]
	}
	return strings.Join(lines[first:last+1], "\n")
}

func floodAwaitEnd(t *testing.T, p *testworld.Peer, terminal string, result protocol.AttachResultMessage) protocol.AttachResultMessage {
	t.Helper()
	for {
		seen := []byte(floodSnapshot(t, result))
		if bytes.Contains(seen, []byte("-lines")) {
			return result
		}
		e := testworld.AwaitEvent(p, "the flood's end or a desync", func(e protocol.WebSocketEvent) bool {
			if protocol.Deref(e.ID) != terminal {
				return false
			}
			if e.Event == protocol.EventPtyOutput {
				seen = append(seen, transportDecodeOutput(t, e)...)
			}
			return e.Event == protocol.EventPtyDesync || bytes.Contains(seen, []byte("-lines"))
		})
		if e.Event != protocol.EventPtyDesync {
			return result
		}
		result = kittyAttach(p, terminal)
	}
}
