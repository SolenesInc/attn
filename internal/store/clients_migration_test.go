package store

import (
	"errors"
	"path/filepath"
	"testing"
	"time"
)

const beforeClientsTable = 1798232284856140 - 1

func TestUpgradeMigratesPairedSendersToClients(t *testing.T) {
	path := filepath.Join(t.TempDir(), "attn.db")
	s, err := newStoreAtVersion(path, beforeClientsTable)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := s.home.db.Exec(`INSERT INTO paired_senders(id, profile_id, name, token_hash, created_at, last_used_at) VALUES('ps-1', 'default', 'Capture', 'hash-ps-1', '2026-12-01T00:00:00Z', '2026-12-01T01:00:00Z')`); err != nil {
		t.Fatal(err)
	}
	if err := s.Close(); err != nil {
		t.Fatal(err)
	}

	s, err = NewWithDB(path)
	if err != nil {
		t.Fatal(err)
	}
	defer s.Close()

	now := time.Date(2026, 12, 21, 10, 0, 0, 0, time.UTC)
	got, err := s.UsePairedSender("hash-ps-1", now)
	if err != nil || got == nil || got.ID != "ps-1" || got.Name != "Capture" || got.ProfileID != "default" {
		t.Fatalf("UsePairedSender after upgrade = %+v, %v", got, err)
	}
	if got.LastUsedAt == nil || *got.LastUsedAt != now.Format(time.RFC3339) {
		t.Fatalf("LastUsedAt not updated on stale use: %+v", got.LastUsedAt)
	}
	if mcpGot, err := s.UseClient("hash-ps-1", "mcp", now); err != nil || mcpGot != nil {
		t.Fatalf("sender token verified as mcp: %+v, %v", mcpGot, err)
	}

	later := now.Add(30 * time.Second)
	cached, err := s.UseClient("hash-ps-1", "sender", later)
	if err != nil || cached == nil || cached.LastUsedAt != now.Format(time.RFC3339) {
		t.Fatalf("last_used_at updated within 60s window: %+v, %v", cached, err)
	}
	afterWindow := now.Add(61 * time.Second)
	refreshed, err := s.UseClient("hash-ps-1", "sender", afterWindow)
	if err != nil || refreshed == nil || refreshed.LastUsedAt != afterWindow.Format(time.RFC3339) {
		t.Fatalf("last_used_at not updated after 60s window: %+v, %v", refreshed, err)
	}
	if live, err := s.ClientTokenLive("hash-ps-1", "sender"); err != nil || !live {
		t.Fatalf("ClientTokenLive(sender) = %v, %v; want true", live, err)
	}
	if live, err := s.ClientTokenLive("hash-ps-1", "mcp"); err != nil || live {
		t.Fatalf("ClientTokenLive(mcp) for sender token = %v, %v; want false", live, err)
	}

	if err := s.AddClient(Client{ID: "mcp-1", ProfileID: "default", Name: "capture", Kind: "mcp", CreatedAt: now.Format(time.RFC3339)}, "hash-mcp-1"); !errors.Is(err, ErrPairedSenderNameTaken) {
		t.Fatalf("duplicate name across kinds err = %v; want ErrPairedSenderNameTaken", err)
	}

	revoked, err := s.RevokeClient("default", "ps-1", "sender")
	if err != nil || !revoked {
		t.Fatalf("RevokeClient = %v, %v", revoked, err)
	}
	if after, err := s.UsePairedSender("hash-ps-1", now); err != nil || after != nil {
		t.Fatalf("revoked token still accepted: %+v, %v", after, err)
	}
	if live, err := s.ClientTokenLive("hash-ps-1", "sender"); err != nil || live {
		t.Fatalf("ClientTokenLive after revoke = %v, %v; want false", live, err)
	}
	var tokenHash *string
	if err := s.home.db.QueryRow(`SELECT token_hash FROM clients WHERE id = 'ps-1'`).Scan(&tokenHash); err != nil || tokenHash != nil {
		t.Fatalf("revoked token_hash = %v, %v; want NULL", tokenHash, err)
	}
	name, found, err := s.ClientName("ps-1")
	if err != nil || !found || name != "Capture" {
		t.Fatalf("ClientName after revoke = %q, %v, %v", name, found, err)
	}

	if err := s.AddClient(Client{ID: "mcp-2", ProfileID: "default", Name: "Capture", Kind: "mcp", CreatedAt: now.Format(time.RFC3339)}, "hash-mcp-2"); err != nil {
		t.Fatalf("reusing revoked name failed: %v", err)
	}
	if deleted, err := s.DeleteClient("default", "mcp-2"); err != nil || !deleted {
		t.Fatalf("DeleteClient = %v, %v", deleted, err)
	}
	if _, found, err := s.ClientName("mcp-2"); err != nil || found {
		t.Fatalf("hard-deleted client still found: %v, %v", found, err)
	}

	profile, _, err := s.CreateProfile("temp")
	if err != nil {
		t.Fatal(err)
	}
	if err := s.AddClient(Client{ID: "mcp-temp", ProfileID: profile.ID, Name: "Bot", Kind: "mcp", CreatedAt: now.Format(time.RFC3339)}, "hash-temp"); err != nil {
		t.Fatal(err)
	}
	if _, _, err := s.DeleteProfile(profile.ID, profile.Revision, 0); err != nil {
		t.Fatal(err)
	}
	var count int
	if err := s.home.db.QueryRow(`SELECT COUNT(*) FROM clients WHERE profile_id = ?`, profile.ID).Scan(&count); err != nil || count != 0 {
		t.Fatalf("clients left after DeleteProfile = %d, %v", count, err)
	}
}
