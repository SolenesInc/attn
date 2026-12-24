package rustvalues

import (
	"runtime"
	"testing"
)

const gardenValues = "../../rust/attn-garden/testdata/values.json"

func TestTheRustDaemonsGardenAndProfilesAnswerAsGos(t *testing.T) {
	if runtime.GOARCH != "amd64" {
		t.Skip("the icon pictures round their pixels otherwise on " + runtime.GOARCH)
	}
	values := map[string]answers{}
	ask := func(name string, answer func(string) string, questions ...string) {
		values[name] = answers{}.ask(answer, questions...)
	}
	askLayouts(ask)
	askProfiles(ask)
	askMigration(ask)
	askGarden(ask)
	askGardenEvents(ask)
	askInbox(ask)
	askCrew(t, ask)
	matches(t, gardenValues, values)
}
