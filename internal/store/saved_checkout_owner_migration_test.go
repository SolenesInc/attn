package store

import (
	"path/filepath"
	"testing"
)

const beforeSavedCheckoutsHaveOwners = 1797504089384047 - 1

func TestUpgradeGivesEachSavedCheckoutTheOnlyProfileWhoseSessionsWorkedThere(t *testing.T) {
	path := filepath.Join(t.TempDir(), "attn.db")
	s, err := newStoreAtVersion(path, beforeSavedCheckoutsHaveOwners)
	if err != nil {
		t.Fatal(err)
	}
	self := s.MachineID()
	for _, statement := range []string{
		`INSERT INTO sessions(id,user_label,directory,host,profile_id) VALUES
			('a1','a','/w/shop--one/src','` + self + `','alpha'),
			('a2','a','/w/shop--two','` + self + `','alpha'),
			('b2','b','/w/shop--two','` + self + `','beta'),
			('far','f','/w/shop--three','machine-far','alpha'),
			('near','n','/w/shop--one-more','` + self + `','beta')`,
		`INSERT INTO saved_checkouts(generation,main_repo,path,branch,phase,ref,created_at,updated_at) VALUES
			('one','/w/shop','/w/shop--one','one','saved','r1','2026-12-01T00:00:00Z','2026-12-01T00:00:00Z'),
			('two','/w/shop','/w/shop--two','two','saved','r2','2026-12-01T00:00:00Z','2026-12-01T00:00:00Z'),
			('three','/w/shop','/w/shop--three','three','saved','r3','2026-12-01T00:00:00Z','2026-12-01T00:00:00Z')`,
	} {
		if _, err := s.home.db.Exec(statement); err != nil {
			t.Fatalf("%s: %v", statement, err)
		}
	}
	if err := s.Close(); err != nil {
		t.Fatal(err)
	}

	s, err = NewWithDB(path)
	if err != nil {
		t.Fatal(err)
	}
	defer s.Close()
	rows, err := s.SavedCheckouts("/w/shop")
	if err != nil {
		t.Fatal(err)
	}
	owners := map[string]string{}
	for _, row := range rows {
		owners[row.Generation] = row.Owner
	}
	want := map[string]string{"one": "alpha", "two": "", "three": ""}
	for generation, owner := range want {
		if owners[generation] != owner {
			t.Errorf("saved checkout %s upgraded to owner %q, want %q", generation, owners[generation], owner)
		}
	}
}
