package store

import (
	"context"
	"maps"
	"path/filepath"
	"testing"
)

func TestAnUpgradeTurnsSurfacesOnWhereViewsOrSurfacesWereOnAndTellsTheOutposts(t *testing.T) {
	const version = 1797888216011167
	for _, c := range []struct {
		name          string
		stored, after map[string]string
	}{
		{"views on alone", map[string]string{"views_enabled": "true"}, map[string]string{"surfaces_enabled": "true"}},
		{"views on, surfaces off", map[string]string{"views_enabled": "true", "surfaces_enabled": "false"}, map[string]string{"surfaces_enabled": "true"}},
		{"views off, surfaces on", map[string]string{"views_enabled": "false", "surfaces_enabled": "true"}, map[string]string{"surfaces_enabled": "true"}},
		{"both on", map[string]string{"views_enabled": "true", "surfaces_enabled": "true"}, map[string]string{"surfaces_enabled": "true"}},
		{"both off", map[string]string{"views_enabled": "false", "surfaces_enabled": "false"}, map[string]string{"surfaces_enabled": "false"}},
		{"views off alone", map[string]string{"views_enabled": "false"}, map[string]string{"surfaces_enabled": "false"}},
		{"surfaces on alone", map[string]string{"surfaces_enabled": "true"}, map[string]string{"surfaces_enabled": "true"}},
		{"surfaces off alone", map[string]string{"surfaces_enabled": "false"}, map[string]string{"surfaces_enabled": "false"}},
		{"neither stored", map[string]string{}, map[string]string{}},
	} {
		t.Run(c.name, func(t *testing.T) {
			path := filepath.Join(t.TempDir(), "home.db")
			older, err := newStoreAtVersion(path, version-1)
			if err != nil {
				t.Fatal(err)
			}
			outpost, err := older.AddOutpost("laptop", "me@laptop")
			if err != nil {
				t.Fatal(err)
			}
			for key, value := range c.stored {
				if err := older.SetSettingChecked(key, value); err != nil {
					t.Fatal(err)
				}
			}
			copied, err := NewWithDB(filepath.Join(t.TempDir(), "home.db"))
			if err != nil {
				t.Fatal(err)
			}
			defer copied.Close()
			sendCopies(t, older, outpost.ID, copied)
			if err := older.Close(); err != nil {
				t.Fatal(err)
			}

			upgraded, err := NewWithDB(path)
			if err != nil {
				t.Fatal(err)
			}
			defer upgraded.Close()
			if got := upgraded.GetAllSettings(); !maps.Equal(got, c.after) {
				t.Errorf("the home's settings after the upgrade = %v, want %v", got, c.after)
			}
			sendCopies(t, upgraded, outpost.ID, copied)
			if got := copied.CopiedSettings("d-home"); !maps.Equal(got, c.after) {
				t.Errorf("the outpost's copies after the upgraded home's next batch = %v, want %v", got, c.after)
			}
		})
	}
}

func sendCopies(t *testing.T, home *Store, host string, outpost *Store) {
	t.Helper()
	batch, err := home.OutboxBatch(host, 1<<20)
	if err != nil {
		t.Fatal(err)
	}
	if len(batch.IDs) == 0 {
		return
	}
	if err := outpost.ApplyCopy(context.Background(), "d-home", batch.Rows); err != nil {
		t.Fatal(err)
	}
	if err := home.AckOutbox(batch.IDs); err != nil {
		t.Fatal(err)
	}
}
