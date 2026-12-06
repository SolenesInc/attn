package store

import (
	"path/filepath"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/protocol"
)

func TestUpgradeRemembersEveryGitHubHostAndForgetsMergedPullRequestsSeenWhileOriginReadItsLastURL(t *testing.T) {
	path := filepath.Join(t.TempDir(), "attn.db")
	s, err := newStoreAtVersion(path, 1793669829108174)
	if err != nil {
		t.Fatal(err)
	}
	cet := time.FixedZone("CET", 60*60)
	before := time.Date(2026, 11, 2, 23, 30, 0, 0, time.UTC).In(cet)
	since := time.Date(2026, 11, 3, 16, 30, 0, 0, cet)
	settled, misread := "/src/shop", "/src/ledger"
	s.RecordRepoMergedBranches(settled, []MergedBranch{{Branch: "feat-cart", Number: 3, URL: "https://github.test/acme/shop/pull/3", HeadSHA: "a1b2c3d4"}}, before)
	s.SetRepoIntegrationBranch(settled, "main", "pull_requests", before)
	s.RecordRepoMergedBranches(misread, []MergedBranch{{Branch: "feat-login", Number: 7, URL: "https://ghe-listed.test/acme/ledger/pull/7", HeadSHA: "e83fa708"}}, since)
	s.SetRepoIntegrationBranch(misread, "release", "pull_requests", since)
	if _, err := s.ReplacePRsOfHosts(map[string][]*protocol.PR{"ghe-polled.test": {{ID: "ghe-polled.test:acme/shop#1", Host: "ghe-polled.test", Repo: "acme/shop", Number: 1, URL: "https://ghe-polled.test/acme/shop/pull/1", Role: "author", State: "waiting"}}}); err != nil {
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
	if merged := s.RepoMergedBranches(misread); len(merged) != 0 {
		t.Errorf("after the upgrade %s still has merged pull requests %v that may belong to another origin URL", misread, merged)
	}
	if record := s.RepoIntegrationBranch(misread); record != nil {
		t.Errorf("after the upgrade %s still has integration branch %+v learned from those pull requests", misread, *record)
	}
	if merged := s.RepoMergedBranches(settled); len(merged) != 1 {
		t.Errorf("after the upgrade %s has merged pull requests %v, want feat-cart recorded before the misread kept", settled, merged)
	}
	if record := s.RepoIntegrationBranch(settled); record == nil || record.Branch != "main" {
		t.Errorf("after the upgrade %s has integration branch %+v, want main kept", settled, record)
	}
	for host, want := range map[string]bool{
		"github.com":      true,
		"ghe-polled.test": true,
		"ghe-listed.test": true,
		"forge.test":      false,
	} {
		if got := s.IsGitHubHost(host); got != want {
			t.Errorf("IsGitHubHost(%s) after the upgrade = %v, want %v", host, got, want)
		}
	}
}
