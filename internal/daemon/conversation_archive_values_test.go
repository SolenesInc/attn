package daemon_test

import (
	"flag"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/daemon"
	"github.com/victorarias/attn/internal/toolhome"
)

const (
	packedConversation = "5f0c2f6e-3c0b-4a57-9d5c-0a3f6b1f2d10"
	packedTranscript   = "{\"type\":\"user\"}\n"
	packedByGo         = "../../rust/attnd/testdata/conversation_by_go.tar.zst"
	packedByRust       = "../../rust/attnd/testdata/conversation_by_rust.tar.zst"
)

func packedFiles(home string) map[string]string {
	folder := filepath.Join(home, ".claude/projects/-work-api", packedConversation)
	return map[string]string{
		folder + ".jsonl":                                            packedTranscript,
		folder + "/subagents/agent-1.jsonl":                          "the subagent\n",
		folder + "/subagents/" + strings.Repeat("é", 100) + ".jsonl": "a long name\n",
		folder + "/tool-results/empty.txt":                           "",
	}
}

func archiveWorld(t *testing.T) (d *daemon.Daemon, home string) {
	t.Helper()
	root := t.TempDir()
	home = filepath.Join(root, "home")
	if err := os.MkdirAll(home, 0o700); err != nil {
		t.Fatal(err)
	}
	t.Setenv(toolhome.EnvVar, home)
	t.Setenv("ATTN_DATA_DIR", root)
	return daemon.NewForTesting(t, filepath.Join(root, "attn.sock")), home
}

func TestTheRustDaemonReadsTheConversationsThatGoPacked(t *testing.T) {
	d, home := archiveWorld(t)
	transcript := ""
	for path, text := range packedFiles(home) {
		if err := os.MkdirAll(filepath.Dir(path), 0o700); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(path, []byte(text), 0o600); err != nil {
			t.Fatal(err)
		}
		if strings.HasSuffix(path, packedConversation+".jsonl") {
			transcript = path
		}
	}
	files := []string{transcript, strings.TrimSuffix(transcript, ".jsonl")}
	archive, err := d.PackConversation("claude", packedConversation, files, int64(len(packedTranscript)))
	if err != nil {
		t.Fatal(err)
	}
	packed, err := os.ReadFile(archive)
	if err != nil {
		t.Fatal(err)
	}
	if flag.Lookup("update").Value.String() == "true" {
		if err := os.WriteFile(packedByGo, packed, 0o644); err != nil {
			t.Fatal(err)
		}
	}
	requirePackedConversation(t, packedByGo)
}

func TestGoReadsTheConversationsThatRustPacked(t *testing.T) {
	requirePackedConversation(t, packedByRust)
}

func requirePackedConversation(t *testing.T, archive string) {
	t.Helper()
	packed, err := os.ReadFile(archive)
	if err != nil {
		t.Fatal(err)
	}
	d, home := archiveWorld(t)
	bytes, err := d.UnpackConversation("claude", packedConversation, packed)
	if err != nil || bytes != int64(len(packedTranscript)) {
		t.Fatalf("unpack %s: %d bytes, %v", archive, bytes, err)
	}
	for path, want := range packedFiles(home) {
		if got, err := os.ReadFile(path); err != nil || string(got) != want {
			t.Errorf("restored %s = %q, %v; want %q", path, got, err, want)
		}
	}
}
