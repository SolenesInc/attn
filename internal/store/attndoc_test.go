package store

import (
	"encoding/json"
	"errors"
	"fmt"
	"path/filepath"
	"strings"
	"testing"
	"time"
)

func TestAttnDocConversionLRUBoundsTTLRenameAndProfileIsolation(t *testing.T) {
	s, err := NewWithDB(filepath.Join(t.TempDir(), "attn.db"))
	if err != nil {
		t.Fatal(err)
	}
	defer s.Close()

	baseTime := time.Date(2026, 12, 1, 12, 0, 0, 0, time.UTC)

	oversized := json.RawMessage(`{"v":1,"blocks":[{"id":"b1","t":"p","c":["` + strings.Repeat("a", AttnDocConversionLRUMaxEntryBytes) + `"]}]}`)
	err = s.SaveAttnDocConversionLRU(AttnDocConversionLRUEntry{
		ProfileID:        "p1",
		CanonicalPath:    "notes/huge",
		ExportedMDSHA256: "sha-huge",
		DocJSON:          oversized,
		ExportedMD:       "huge\n",
		UpdatedAt:        baseTime,
	})
	if !errors.Is(err, ErrAttnDocConversionLRUTooLarge) {
		t.Fatalf("oversized SaveAttnDocConversionLRU = %v, want ErrAttnDocConversionLRUTooLarge", err)
	}

	if err := s.SaveAttnDocConversionLRU(AttnDocConversionLRUEntry{
		ProfileID:        "p1",
		CanonicalPath:    "notes/spec",
		ExportedMDSHA256: "sha-spec",
		DocJSON:          json.RawMessage(`{"v":1,"page":{"width":"wide"},"blocks":[]}`),
		ExportedMD:       "# Spec\n",
		UpdatedAt:        baseTime,
	}); err != nil {
		t.Fatal(err)
	}

	got, found, err := s.LookupAttnDocConversionLRU("p1", "notes/spec", "different-hash", baseTime.Add(time.Hour))
	if err != nil || !found || got.CanonicalPath != "notes/spec" {
		t.Fatalf("path lookup = (%+v, %v, %v), want found", got, found, err)
	}

	renamed, found, err := s.LookupAttnDocConversionLRU("p1", "notes/renamed-spec", "sha-spec", baseTime.Add(time.Hour))
	if err != nil || !found || renamed.CanonicalPath != "notes/spec" {
		t.Fatalf("rename hash fallback = (%+v, %v, %v), want found", renamed, found, err)
	}

	_, foundOther, err := s.LookupAttnDocConversionLRU("p2", "notes/spec", "sha-spec", baseTime.Add(time.Hour))
	if err != nil || foundOther {
		t.Fatalf("cross-profile lookup leaked: found=%v err=%v", foundOther, err)
	}

	_, foundExpired, err := s.LookupAttnDocConversionLRU("p1", "notes/spec", "sha-spec", baseTime.Add(AttnDocConversionLRUTTL+time.Second))
	if err != nil || foundExpired {
		t.Fatalf("expired entry returned: found=%v err=%v", foundExpired, err)
	}

	if err := s.SaveAttnDocConversionLRU(AttnDocConversionLRUEntry{
		ProfileID:        "p2",
		CanonicalPath:    "notes/keep",
		ExportedMDSHA256: "sha-p2",
		DocJSON:          json.RawMessage(`{"v":1,"blocks":[]}`),
		ExportedMD:       "p2\n",
		UpdatedAt:        baseTime,
	}); err != nil {
		t.Fatal(err)
	}

	payload := json.RawMessage(`{"v":1,"blocks":[{"id":"b1","t":"p","c":["` + strings.Repeat("x", 1800*1024) + `"]}]}`)
	for i := range 20 {
		if err := s.SaveAttnDocConversionLRU(AttnDocConversionLRUEntry{
			ProfileID:        "p1",
			CanonicalPath:    fmt.Sprintf("notes/bulk-%02d", i),
			ExportedMDSHA256: fmt.Sprintf("sha-%02d", i),
			DocJSON:          payload,
			ExportedMD:       "bulk\n",
			UpdatedAt:        baseTime.Add(time.Duration(i+1) * time.Minute),
		}); err != nil {
			t.Fatalf("bulk save %d: %v", i, err)
		}
	}

	if _, foundOld, err := s.LookupAttnDocConversionLRU("p1", "notes/bulk-00", "sha-00", baseTime.Add(time.Hour)); err != nil || foundOld {
		t.Fatalf("oldest entry should have been evicted under 32 MiB budget: found=%v err=%v", foundOld, err)
	}
	if _, foundNew, err := s.LookupAttnDocConversionLRU("p1", "notes/bulk-19", "sha-19", baseTime.Add(time.Hour)); err != nil || !foundNew {
		t.Fatalf("newest entry should survive 32 MiB eviction: found=%v err=%v", foundNew, err)
	}
	if _, foundP2, err := s.LookupAttnDocConversionLRU("p2", "notes/keep", "sha-p2", baseTime.Add(time.Hour)); err != nil || !foundP2 {
		t.Fatalf("older profile p2 entry should survive p1 32 MiB eviction: found=%v err=%v", foundP2, err)
	}
}

func TestDeleteProfileClearsAttnDocConversionLRUAndLinkedCopies(t *testing.T) {
	s, err := NewWithDB(filepath.Join(t.TempDir(), "attn.db"))
	if err != nil {
		t.Fatal(err)
	}
	defer s.Close()

	work, _, err := s.CreateProfile("Work")
	if err != nil {
		t.Fatal(err)
	}
	now := time.Now().UTC()
	if err := s.SaveAttnDocConversionLRU(AttnDocConversionLRUEntry{
		ProfileID:        work.ID,
		CanonicalPath:    "notes/spec",
		ExportedMDSHA256: "sha-work",
		DocJSON:          json.RawMessage(`{"v":1,"blocks":[]}`),
		ExportedMD:       "# Work\n",
		UpdatedAt:        now,
	}); err != nil {
		t.Fatal(err)
	}
	if err := s.SaveAttnDocLinkedCopy(AttnDocLinkedCopy{
		ProfileID:         work.ID,
		NotebookPath:      "linked/spec.attndoc",
		SourceMachinePath: "/repo/spec.md",
		BaseSHA256:        "sha-repo",
		BaseContent:       "# Repo\n",
		SlicesJSON:        json.RawMessage(`[]`),
	}); err != nil {
		t.Fatal(err)
	}

	if _, _, err := s.DeleteProfile(work.ID, work.Revision, 0); err != nil {
		t.Fatal(err)
	}
	if _, found, err := s.LookupAttnDocConversionLRU(work.ID, "notes/spec", "sha-work", now); err != nil || found {
		t.Fatalf("conversion LRU survived profile deletion: found=%v err=%v", found, err)
	}
	if _, _, found, err := s.AttnDocLinkedCopySource(work.ID, "linked/spec.attndoc"); err != nil || found {
		t.Fatalf("linked copy survived profile deletion: found=%v err=%v", found, err)
	}
}
