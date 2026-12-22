package daemon_test

import (
	"encoding/json"
	"fmt"
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/cloudlink"
	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/fakeagent"
	mod "github.com/victorarias/attn/internal/modules"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/protocol/homegateway"
	"github.com/victorarias/attn/internal/testworld"
)

type phoneAttnData map[string]json.RawMessage

func (p *testPhone) moduleSources() []homegateway.HomeGatewayModule {
	p.t.Helper()
	var message homegateway.HomeGatewayModuleSources
	p.next("module_sources", &message)
	return message.Modules
}

func (p *testPhone) attnChanges() []homegateway.HomeGatewayDataChange {
	p.t.Helper()
	var message homegateway.HomeGatewayAttnData
	p.next("attn_data", &message)
	return message.Changes
}

// keepUntil folds attn_data frames into data, as the phone does, until done holds.
func (p *testPhone) keepUntil(data phoneAttnData, done func(phoneAttnData) bool) {
	p.t.Helper()
	for !done(data) {
		for _, change := range p.attnChanges() {
			key := mod.FormatPath(change.Path)
			if change.Value == nil {
				delete(data, key)
				continue
			}
			raw, _ := json.Marshal(change.Value)
			data[key] = raw
		}
	}
}

func (d phoneAttnData) session(t *testing.T, id string) protocol.Session {
	t.Helper()
	key := mod.FormatPath([]string{"attn", "sessions", id})
	var session protocol.Session
	if err := json.Unmarshal(d[key], &session); err != nil {
		t.Fatalf("%s = %s: %v", key, d[key], err)
	}
	return session
}

func (d phoneAttnData) field(t *testing.T, path []string, field string) any {
	t.Helper()
	key := mod.FormatPath(path)
	var value map[string]any
	if err := json.Unmarshal(d[key], &value); err != nil {
		t.Fatalf("%s = %s: %v", key, d[key], err)
	}
	return value[field]
}

// holdsWhatTheGuideNames asserts that the item at path has every field the module guide's type
// requires and none it does not name.
func (d phoneAttnData) holdsWhatTheGuideNames(t *testing.T, path []string, guideType string) {
	t.Helper()
	_, after, found := strings.Cut(mod.Types(), "export type "+guideType+" = {\n")
	fields, _, ended := strings.Cut(after, "\n}")
	if !found || !ended {
		t.Fatalf("the module guide has no type %s", guideType)
	}
	var item map[string]any
	if err := json.Unmarshal(d[mod.FormatPath(path)], &item); err != nil {
		t.Fatal(err)
	}
	for line := range strings.Lines(fields) {
		name, kind, _ := strings.Cut(strings.TrimSpace(line), ": ")
		kind, _, _ = strings.Cut(kind, ",")
		if _, sent := item[name]; !sent && !strings.HasSuffix(kind, "?") {
			t.Errorf("%s = %v lacks %s, which the module guide's %s requires", mod.FormatPath(path), item, name, guideType)
		}
		delete(item, name)
	}
	if len(item) != 0 {
		t.Errorf("%s has %v, which the module guide's %s does not name", mod.FormatPath(path), item, guideType)
	}
}

func TestModulesReachAPhoneWithTheAttnDataADesktopScreenReads(t *testing.T) {
	requireModuleChecker(t)
	w := newWorld(t)
	app, cli := w.App(), w.Client()
	setSetting(t, app, "phone_access_enabled", "true")
	setSetting(t, app, "asks_enabled", "true")
	placeSessions(t, w, app, cli, "s1", "s2")
	profile := app.SelectedProfile()
	other := createProfile(app, "Work")
	if err := w.InjectSession("theirs", "theirs", w.Path("theirs"), "claude", other.ID); err != nil {
		t.Fatal(err)
	}

	phone := connectPhone(t, w, "phone-a", profile)
	phone.welcomed()

	setSetting(t, app, "modules_enabled", "true")
	modules := phone.moduleSources()
	if len(modules) != 1 || modules[0].Name != "sessions" || !strings.Contains(fmt.Sprint(modules[0].Files["sessions.luau"]), `store.of("attn")`) {
		t.Fatalf("modules = %+v, want the built-in sessions module with its script", modules)
	}
	if screens := modules[0].Screens; len(screens) != 3 || screens[1].Name != "home" || screens[1].Place != "tile" || screens[2].Name != "sessions" || screens[2].Place != "sidebar" {
		t.Fatalf("sessions screens = %+v, want the title bar's bar, home in a tile and sessions in the sidebar", screens)
	}
	if _, sent := modules[0].Files["bar.luau"]; !sent {
		t.Fatal("the phone lacks bar.luau, the script of the title bar's screen")
	}

	data := phoneAttnData{}
	phone.keepUntil(data, func(d phoneAttnData) bool {
		return d[`["attn","sessions","s1"]`] != nil && d[`["attn","sessions","s2"]`] != nil && d[`["attn","placements","s2"]`] != nil && d[`["attn","settings","modules_enabled"]`] != nil
	})
	if _, theirs := data[`["attn","sessions","theirs"]`]; theirs {
		t.Fatal("the phone got a session of another profile")
	}
	desktop := app.Pane("s1").DesktopID
	for i, id := range []string{"s1", "s2"} {
		shown := testworld.AwaitSession(app, id, func(protocol.Session) bool { return true })
		if got := data.session(t, id); got.ID != shown.ID || got.ProfileID != profile || got.State != shown.State {
			t.Fatalf("%s = %+v, want the session the app shows %+v", mod.FormatPath([]string{"attn", "sessions", id}), got, shown)
		}
		placement := []string{"attn", "placements", id}
		if got := data.field(t, placement, "desktop"); got != desktop {
			t.Fatalf("%s desktop = %v, want %s", mod.FormatPath(placement), got, desktop)
		}
		if got := data.field(t, placement, "order"); got != float64(i+1) {
			t.Fatalf("%s order = %v, want %d", mod.FormatPath(placement), got, i+1)
		}
	}
	if data[mod.FormatPath([]string{"attn", "desktops", desktop})] == nil || data.field(t, []string{"attn", "machines", "local"}, "reachable") != true {
		t.Fatalf("attn data %v lacks the sessions' desktop or the local machine", data)
	}
	if got := string(data[`["attn","settings","modules_enabled"]`]); got != `"true"` {
		t.Fatalf(`["attn","settings","modules_enabled"] = %s, want "true"`, got)
	}

	until := time.Now().Add(time.Hour).UTC().Format(time.RFC3339Nano)
	app.Send(protocol.SnoozeTurnMessage{Cmd: protocol.CmdSnoozeTurn, SessionID: "s1", Until: until})
	phone.keepUntil(data, func(d phoneAttnData) bool { return d.session(t, "s1").TurnSnoozedUntil != nil })
	asked, err := cli.AskOpen("s2", "", ":::question\nShip it?\n- [ ] Yes\n:::\n", "", w.Path("docs"))
	if err != nil {
		t.Fatal(err)
	}
	var changed []homegateway.HomeGatewayDataChange
	for len(changed) == 0 || data[`["attn","open_asks","s2"]`] == nil {
		changed = phone.attnChanges()
		for _, change := range changed {
			key := mod.FormatPath(change.Path)
			if key == `["attn","sessions","s1"]` {
				t.Fatalf("an ask for s2 sent s1 again: %+v", changed)
			}
			if raw, err := json.Marshal(change.Value); err == nil && change.Value != nil {
				data[key] = raw
			}
		}
	}
	if got := data.field(t, []string{"attn", "open_asks", "s2"}, "open"); got != float64(1) {
		t.Fatalf(`["attn","open_asks","s2"] open = %v, want 1`, got)
	}
	ask := []string{"attn", "asks", asked.ID}
	phone.keepUntil(data, func(d phoneAttnData) bool { return d[mod.FormatPath(ask)] != nil })
	if data.field(t, ask, "session") != "s2" || data.field(t, ask, "subject") != asked.Subject || data.field(t, ask, "questions") != float64(1) {
		t.Fatalf("%s = %s, want s2's ask %q with its one question", mod.FormatPath(ask), data[mod.FormatPath(ask)], asked.Subject)
	}
	data.holdsWhatTheGuideNames(t, ask, "Ask")
	if err := cli.AskClose("s2", asked.ID, "settled"); err != nil {
		t.Fatal(err)
	}
	phone.keepUntil(data, func(d phoneAttnData) bool { return d[mod.FormatPath(ask)] == nil })

	asTender := cli.WithGardenProfile(profile, "s2")
	planted, err := asTender.SeedPlant("s2", "Ship the release", "Ship it.", "", "")
	if err != nil {
		t.Fatal(err)
	}
	if _, err := asTender.SeedTransition("s2", planted.ID, "tend", "", false, client.SeedTransitionOptions{}); err != nil {
		t.Fatal(err)
	}
	if _, err := asTender.SeedWait(planted.ID, client.SeedWaitOptions{Note: "Land after review", In: "6h", Stay: true}); err != nil {
		t.Fatal(err)
	}
	wait := []string{"attn", "waits", planted.ID}
	phone.keepUntil(data, func(d phoneAttnData) bool { return d[mod.FormatPath(wait)] != nil })
	if _, kept := data[`["attn","sessions","s1"]`]; !kept {
		t.Fatal("setting a wait took s1 off the phone")
	}
	if data.field(t, wait, "title") != "Ship the release" || data.field(t, wait, "next") != "Land after review" || data.field(t, wait, "wakes") != "open_session" {
		t.Fatalf("%s = %s, want the wait s2 set", mod.FormatPath(wait), data[mod.FormatPath(wait)])
	}
	data.holdsWhatTheGuideNames(t, wait, "Wait")
	if _, err := asTender.SeedPlant("s2", "Write the notes", "Write them.", "", ""); err != nil {
		t.Fatal(err)
	}
	if _, err := asTender.SeedWait(planted.ID, client.SeedWaitOptions{Clear: true}); err != nil {
		t.Fatal(err)
	}
	if ended := phone.attnChanges(); len(ended) != 1 || !slices.Equal(ended[0].Path, wait) || ended[0].Value != nil {
		t.Fatalf("a seed planted and then a wait ended sent %+v, want only the wait's removal", ended)
	}
	delete(data, mod.FormatPath(wait))

	runModule[protocol.ModuleResult](t, cli, "module new", command.ModuleNewArgs{Module: "board"})
	if modules := phone.moduleSources(); len(modules) != 2 || modules[0].Name != "board" || modules[0].Version != 1 {
		t.Fatalf("after making board the phone got modules %+v, want board version 1 beside sessions", modules)
	}
	setSetting(t, app, "modules_enabled", "false")
	if modules := phone.moduleSources(); len(modules) != 0 {
		t.Fatalf("after modules turned off the phone got modules %+v, want none", modules)
	}
	phone.keepUntil(data, func(d phoneAttnData) bool { return len(d) == 0 })
}

func TestModulesAndValuesLargerThanAFrameReachAPhoneWhole(t *testing.T) {
	requireModuleChecker(t)
	w := newWorld(t)
	app, cli := w.App(), w.Client()
	setSetting(t, app, "phone_access_enabled", "true")
	setSetting(t, app, "modules_enabled", "true")
	placeSessions(t, w, app, cli, "s1")
	profile := app.SelectedProfile()
	board := newModuleFolder(t, cli, "board")
	phone := connectPhone(t, w, "phone-a", profile)
	phone.welcomed()
	if modules := phone.moduleSources(); len(modules) != 1 || modules[0].Name != "sessions" {
		t.Fatalf("modules = %+v, want the built-in sessions module", modules)
	}

	words := "-- " + strings.Repeat("x", cloudlink.MaxMessageBytes) + "\n"
	writeModuleFiles(t, board, map[string]string{"words.luau": words})
	runModule[protocol.ModuleApplyResult](t, cli, "module apply", command.ModuleApplyArgs{Module: "board"})
	modules := phone.moduleSources()
	if len(modules) != 2 || modules[0].Name != "board" || modules[1].Name != "sessions" {
		t.Fatalf("after applying a board past a frame the phone got modules %+v, want board beside sessions", modules)
	}
	if got, _ := modules[0].Files["words.luau"].(string); got != words {
		t.Fatalf("board's words.luau reached the phone as %d bytes, want the %d the home holds", len(got), len(words))
	}

	label := strings.Repeat("l", cloudlink.MaxMessageBytes)
	if err := w.InjectSession("long", label, w.Path("long"), "claude", profile); err != nil {
		t.Fatal(err)
	}
	data := phoneAttnData{}
	phone.keepUntil(data, func(d phoneAttnData) bool { return d[`["attn","sessions","long"]`] != nil })
	if got := data.session(t, "long").Label; got != label {
		t.Fatalf(`["attn","sessions","long"] reached the phone with a label of %d bytes, want %d`, len(got), len(label))
	}
}

func TestModulesSkipAPhoneBuiltBeforePartFrames(t *testing.T) {
	requireModuleChecker(t)
	w := newWorld(t)
	app := w.App()
	setSetting(t, app, "phone_access_enabled", "true")
	setSetting(t, app, "modules_enabled", "true")
	profile := app.SelectedProfile()
	for _, phoneBuild := range []struct {
		api     int
		modules bool
	}{{protocol.HomeGatewayPartsAPI - 1, false}, {32, false}, {33, true}} {
		phone := connectPhone(t, w, fmt.Sprintf("phone-%d", phoneBuild.api), profile)
		phone.hello(phoneBuild.api)
		var welcome homegateway.HomeGatewayWelcome
		phone.next("welcome", &welcome)
		phone.send(homegateway.HomeGatewayPing{Cmd: "ping"})
		got := map[string]bool{}
		guard := time.NewTimer(fakeagent.HangGuard)
		for !got["pong"] {
			var head struct {
				Event string `json:"event"`
			}
			_ = json.Unmarshal(phone.receive(guard, "pong"), &head)
			got[head.Event] = true
		}
		guard.Stop()
		if got["module_sources"] != phoneBuild.modules || got["attn_data"] != phoneBuild.modules {
			t.Fatalf("a phone of api %d got module_sources %v and attn_data %v before its pong, want %v", phoneBuild.api, got["module_sources"], got["attn_data"], phoneBuild.modules)
		}
	}
}
