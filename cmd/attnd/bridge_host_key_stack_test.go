package main_test

import (
	"crypto/ed25519"
	"crypto/rand"
	"database/sql"
	"encoding/pem"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/bridge"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
	"golang.org/x/crypto/ssh"
)

func bridgeHostKeyOf(t *testing.T, s *testworld.Stack) string {
	t.Helper()
	key, err := bridge.PublicHostKey(filepath.Join(s.Dir, "bridge_host_key"))
	if err != nil {
		t.Fatal(err)
	}
	if !strings.HasPrefix(key, ssh.KeyAlgoMLDSA65+" ") {
		t.Fatalf("bridge host key is %.40s…, want %s", key, ssh.KeyAlgoMLDSA65)
	}
	return key
}

// pairedBeforeMLDSA leaves outpost's data folder and the home's row for it as a build before ML-DSA left them: the
// outpost's bridge host key file holds one Ed25519 key, and the home pins it.
func pairedBeforeMLDSA(t *testing.T, home, outpost *testworld.Stack, row string) string {
	t.Helper()
	_, private, err := ed25519.GenerateKey(rand.Reader)
	if err != nil {
		t.Fatal(err)
	}
	block, err := ssh.MarshalPrivateKey(private, "attn bridge")
	if err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(outpost.Dir, "bridge_host_key"), pem.EncodeToMemory(block), 0600); err != nil {
		t.Fatal(err)
	}
	public, err := ssh.NewPublicKey(private.Public())
	if err != nil {
		t.Fatal(err)
	}
	pinned := strings.TrimSpace(string(ssh.MarshalAuthorizedKey(public)))
	db, err := sql.Open("sqlite3", filepath.Join(home.Dir, "attn.db"))
	if err != nil {
		t.Fatal(err)
	}
	defer db.Close()
	if result, err := db.Exec(`UPDATE machines SET host_key = ? WHERE id = ?`, pinned, row); err != nil {
		t.Fatal(err)
	} else if n, _ := result.RowsAffected(); n != 1 {
		t.Fatalf("pinned %d machines named %s, want 1", n, row)
	}
	return pinned
}

func awaitConnectedPinnedTo(p *testworld.Peer, id string, pinned func(fingerprint string) bool) protocol.OutpostInfo {
	p.T.Helper()
	matches := func(row protocol.OutpostInfo) bool {
		return row.ID == id && row.State == protocol.OutpostStateConnected && pinned(protocol.Deref(row.HostKeyFingerprint))
	}
	for _, row := range p.Initial.Outposts {
		if matches(row) {
			return row
		}
	}
	var found protocol.OutpostInfo
	testworld.Await(p, protocol.EventOutpostsUpdated, func(m protocol.OutpostsUpdatedMessage) bool {
		for _, row := range m.Outposts {
			if matches(row) {
				found = row
				return true
			}
		}
		return false
	})
	return found
}

func requirePinnedTo(t *testing.T, row protocol.OutpostInfo, outpost *testworld.Stack) {
	t.Helper()
	if want := (bridge.Pin{HostKey: bridgeHostKeyOf(t, outpost)}).Fingerprint(); protocol.Deref(row.HostKeyFingerprint) != want {
		t.Fatalf("the home pins %s, want the outpost's ML-DSA key %s", protocol.Deref(row.HostKeyFingerprint), want)
	}
}

func fingerprintOf(key string) string { return (bridge.Pin{HostKey: key}).Fingerprint() }

func pinnedTo(key string) func(string) bool {
	want := fingerprintOf(key)
	return func(fingerprint string) bool { return fingerprint == want }
}

func pinnedOtherThan(key string) func(string) bool {
	old := fingerprintOf(key)
	return func(fingerprint string) bool { return fingerprint != "" && fingerprint != old }
}

func TestAMachinePairedBeforeMLDSAMovesItsBridgeKeyToMLDSAWithoutRePairing(t *testing.T) {
	t.Parallel()
	t.Run("an outpost the home dials", func(t *testing.T) {
		tunnel := testworld.NewSSH(t)
		remote, home := testworld.NewStack(t), testworld.NewStack(t)
		for _, s := range []*testworld.Stack{remote, home} {
			tunnel.Use(s.World)
			s.Start()
		}
		address := bridgeAddress(t)
		tunnel.Route(address, remote)
		p := home.App()
		p.Send(protocol.AddOutpostMessage{Cmd: protocol.CmdAddOutpost, Name: "outpost", Destination: address})
		first := outpostState(p, "outpost", protocol.OutpostStateConnected)
		requirePinnedTo(t, first, remote)

		home.Stop()
		remote.Stop()
		legacy := pairedBeforeMLDSA(t, home, remote, first.ID)
		remote.Start()
		home.Start()
		moved := awaitConnectedPinnedTo(home.App(), first.ID, pinnedOtherThan(legacy))
		requirePinnedTo(t, moved, remote)
		if protocol.Deref(moved.DaemonID) != protocol.Deref(first.DaemonID) {
			t.Fatalf("daemon id changed %s -> %s", protocol.Deref(first.DaemonID), protocol.Deref(moved.DaemonID))
		}
		t.Logf("the home re-pinned %s to %s", fingerprintOf(legacy), protocol.Deref(moved.HostKeyFingerprint))

		home.Stop()
		home.Start()
		awaitConnectedPinnedTo(home.App(), first.ID, pinnedTo(bridgeHostKeyOf(t, remote)))
	})
	t.Run("a machine that dials its home", func(t *testing.T) {
		w := newReverseWorld(t)
		row := w.join()
		requirePinnedTo(t, row, w.laptop)

		w.laptop.Stop()
		w.home.Stop()
		legacy := pairedBeforeMLDSA(t, w.home, w.laptop, row.ID)
		w.home.Start()
		w.laptop.Start()
		moved := awaitConnectedPinnedTo(w.home.App(), row.ID, pinnedOtherThan(legacy))
		requirePinnedTo(t, moved, w.laptop)
		t.Logf("the home re-pinned %s to %s", fingerprintOf(legacy), protocol.Deref(moved.HostKeyFingerprint))

		w.laptop.Stop()
		w.laptop.Start()
		awaitConnectedPinnedTo(w.home.App(), row.ID, pinnedTo(bridgeHostKeyOf(t, w.laptop)))
	})
}
