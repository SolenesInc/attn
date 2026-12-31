package daemon_test

import (
	"testing"

	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestBrowserFavoritesStayInTheirProfile(t *testing.T) {
	w := newWorld(t)
	app := w.App()
	const starred = `[{"url":"https://example.com/","name":"Example"}]`
	home := protocol.Deref(app.Initial.SelectedProfileID)
	setSetting(t, app, "browser.favorites", starred)
	other := createProfile(app, "Other").ID
	for _, want := range []struct{ profile, favorites string }{{string(other), ""}, {string(home), starred}} {
		mark := len(app.Log())
		selectProfile(app, want.profile)
		got := testworld.AwaitSince(app, mark, protocol.EventSettingsUpdated, func(m protocol.SettingsUpdatedMessage) bool {
			return string(protocol.Deref(m.ProfileID)) == want.profile
		}).Settings["browser.favorites"]
		if got != want.favorites {
			t.Errorf("profile %s has favorites %v, want %q", want.profile, got, want.favorites)
		}
	}
}
