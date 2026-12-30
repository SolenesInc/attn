package daemon_test

import (
	"encoding/json"
	"fmt"
	"maps"
	"os"
	"path/filepath"
	"reflect"
	"strings"
	"testing"
	"time"

	"github.com/google/uuid"

	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/github/mockserver"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/protocol/homegateway"
	"github.com/victorarias/attn/internal/testworld"
)

const deskCardManifest = deskManifest + `
[data.draft]

[screen.reply]
place  = "chat"
script = "reply.luau"

[screen.board]
place  = "tile"
script = "board.luau"
`

const deskCardScript = `return function(data, subject) return ui.text { text = "Reply" } end`

type cardWorld struct {
	t       *testing.T
	w       *world
	app     *testworld.Peer
	cli     *client.Client
	profile string
	calls   string
}

func newCardWorld(t *testing.T) cardWorld {
	t.Helper()
	requireModuleChecker(t)
	w, app, cli := newModulesWorld(t)
	return cardWorldIn(t, w, app, cli)
}

func cardWorldIn(t *testing.T, w *world, app *testworld.Peer, cli *client.Client) cardWorld {
	t.Helper()
	setSetting(t, app, "phone_access_enabled", "true")
	calls, profile := newDeskModule(t, w, app, cli)
	folder := moduleFolder(t, cli, "desk")
	writeModuleFiles(t, folder, map[string]string{"module.toml": deskCardManifest, "reply.luau": deskCardScript, "board.luau": deskCardScript})
	runFolder(t, cli, "desk")
	return cardWorld{t: t, w: w, app: app, cli: cli, profile: profile, calls: calls}
}

type cardPhone struct {
	*testPhone
	held map[string]map[string]any
}

func (c cardWorld) puts(path, value string) {
	c.t.Helper()
	asPerson[protocol.ModuleDataChangeResult](c.t, c.cli, "module data put", command.ModuleDataPutArgs{Module: "desk", Path: json.RawMessage(path), Value: value})
}

func (c cardWorld) phone(name, profile string) cardPhone {
	c.t.Helper()
	phone := connectPhone(c.t, c.w, name, profile)
	phone.welcomed()
	return cardPhone{testPhone: phone, held: map[string]map[string]any{}}
}

func (p cardPhone) watches(module string, subjects ...any) {
	p.t.Helper()
	p.send(homegateway.HomeGatewayCardWatch{Cmd: "card_watch", Module: module, Subjects: subjects})
}

func (p cardPhone) takes(changed homegateway.HomeGatewayModuleChanged) {
	if changed.Reset {
		p.held[changed.Module] = map[string]any{}
	}
	for _, change := range changed.Changes {
		at := p.held[changed.Module]
		for _, key := range change.Path[:len(change.Path)-1] {
			if next, is := at[key].(map[string]any); is {
				at = next
				continue
			}
			next := map[string]any{}
			at[key], at = next, next
		}
		last := change.Path[len(change.Path)-1]
		if change.Value == nil {
			delete(at, last)
		} else {
			at[last] = change.Value
		}
	}
}

func (p cardPhone) hears(what string) (changed *homegateway.HomeGatewayModuleChanged, result homegateway.HomeGatewayModuleResult) {
	p.t.Helper()
	guard := time.NewTimer(fakeagent.HangGuard)
	defer guard.Stop()
	for {
		frame := p.receive(guard, what)
		switch eventOf(frame) {
		case "module_changed":
			changed = &homegateway.HomeGatewayModuleChanged{}
			if err := json.Unmarshal(frame, changed); err != nil {
				p.t.Fatalf("decode %s: %v", frame, err)
			}
			p.takes(*changed)
			return changed, result
		case "module_result":
			if err := json.Unmarshal(frame, &result); err != nil {
				p.t.Fatalf("decode %s: %v", frame, err)
			}
			return nil, result
		}
	}
}

func (p cardPhone) told(module string) homegateway.HomeGatewayModuleChanged {
	p.t.Helper()
	for {
		if changed, _ := p.hears("a change of " + module); changed != nil && changed.Module == module {
			return *changed
		}
	}
}

func (p cardPhone) at(module string, path ...string) any {
	var at any = p.held[module]
	for _, key := range append([]string{module}, path...) {
		fields, _ := at.(map[string]any)
		at = fields[key]
	}
	return at
}

func (p cardPhone) holds(want any, module string, path ...string) {
	p.t.Helper()
	for !reflect.DeepEqual(p.at(module, path...), want) {
		p.hears(fmt.Sprintf("%s %v to be %v", module, path, want))
	}
}

func (p cardPhone) runs(name string, args map[string]any, change func(*homegateway.HomeGatewayModuleRun)) homegateway.HomeGatewayModuleResult {
	p.t.Helper()
	request := uuid.NewString()
	run := homegateway.HomeGatewayModuleRun{Cmd: "module_run", RequestID: request, RunID: "run-" + request, Module: "desk", Command: name, Args: args}
	if change != nil {
		change(&run)
	}
	p.send(run)
	return p.result(request)
}

func (p cardPhone) result(request string) homegateway.HomeGatewayModuleResult {
	p.t.Helper()
	for {
		if changed, result := p.hears("the answer to " + request); changed == nil && result.RequestID == request {
			return result
		}
	}
}

func (p cardPhone) writes(module string, value any, path ...string) homegateway.HomeGatewayModuleResult {
	p.t.Helper()
	request := uuid.NewString()
	p.send(homegateway.HomeGatewayModuleWrite{Cmd: "module_write", RequestID: request, Module: module, Path: path, Value: value})
	return p.result(request)
}

func (p cardPhone) ended(result homegateway.HomeGatewayModuleResult, want homegateway.HomeGatewayActionOutcome, reason string) {
	p.t.Helper()
	if protocol.Deref(result.Outcome) != want || !strings.Contains(protocol.Deref(result.Reason), reason) {
		p.t.Fatalf("it ended as %s (reason %q, confirm %+v), want %s with a reason naming %q", protocol.Deref(result.Outcome), protocol.Deref(result.Reason), result.Confirm, want, reason)
	}
}

func TestModulesSendAPhoneTheirCardAndDataOnlyWhileItWatchesThem(t *testing.T) {
	c := newCardWorld(t)
	c.puts(`["inbox","12"]`, `{"text":"hi","at":[1,2]}`)
	phone, idle := c.phone("phone", c.profile), c.phone("idle", c.profile)

	phone.watches("desk", map[string]any{"chat": "12"})
	first := phone.told("desk")
	if !first.Reset || first.Source == nil || first.Source.Files["reply.luau"] != deskCardScript ||
		!reflect.DeepEqual(first.Source.Screens, []homegateway.HomeGatewayCardScreen{{Name: "board", Script: protocol.Ptr("board.luau")}, {Name: "reply", Script: protocol.Ptr("reply.luau")}}) {
		t.Fatalf("watching desk answered %+v, want its files and its screens", first)
	}
	if want := any(map[string]any{"12": map[string]any{"text": "hi", "at": []any{1.0, 2.0}}}); !reflect.DeepEqual(phone.at("desk", "inbox"), want) {
		t.Fatalf("the phone holds %v of desk, want inbox %v", phone.held["desk"], want)
	}
	phone.holds("s1", "attn", "sessions", "s1", "id")

	c.puts(`["inbox","13"]`, `"new"`)
	if changed := phone.told("desk"); changed.Reset || changed.Source != nil || len(changed.Changes) != 1 || phone.at("desk", "inbox", "13") != "new" {
		t.Fatalf("one new line sent %+v, want only that line", changed)
	}
	asPerson[protocol.ModuleDataChangeResult](t, c.cli, "module data remove", command.ModuleDataRemoveArgs{Module: "desk", Path: json.RawMessage(`["inbox","12"]`)})
	phone.holds(map[string]any{"13": "new"}, "desk", "inbox")

	idle.hearsNo("module_changed")
	phone.send(homegateway.HomeGatewayCardUnwatch{Cmd: "card_unwatch", Module: "desk"})
	phone.hearsNo("module_changed")
	c.puts(`["inbox","14"]`, `"unseen"`)
	phone.hearsNo("module_changed")

	phone.watches("desk")
	again := phone.told("desk")
	if inbox := phone.at("desk", "inbox"); !again.Reset || again.Source == nil || !reflect.DeepEqual(inbox, map[string]any{"13": "new", "14": "unseen"}) {
		t.Fatalf("watching desk again answered %+v, want the whole module with what changed meanwhile", again)
	}
	runModule[protocol.ModuleRemoveResult](t, c.cli, "module remove", command.ModuleRemoveArgs{Module: "desk"})
	for gone := phone.told("desk"); !protocol.Deref(gone.Gone); gone = phone.told("desk") {
	}
}

func TestModulesSendAPhoneTheirTileScreensFromHomeGatewayAPI53On(t *testing.T) {
	c := newCardWorld(t)
	before := cardPhone{testPhone: connectPhone(t, c.w, "before", c.profile), held: map[string]map[string]any{}}
	before.hello(52)
	before.watches("desk")
	if screens := before.told("desk").Source.Screens; len(screens) != 1 || screens[0].Name != "reply" {
		t.Fatalf("a phone of api 52 has the screens %+v, want only the one for a chat", screens)
	}
}

func TestModulesTellAPhoneTheModelOfTheBotWhosePageItShows(t *testing.T) {
	b := newWorkerWorld(t)
	setSetting(t, b.app, "phone_access_enabled", "true")
	setSetting(t, b.app, "modules_enabled", "true")
	session := string(b.bot.SessionID)
	requireTalked(t, "pick opus at high", pickModel(t, b.app, session, "model-1", "claude-opus-fake", "high"))

	phone := cardWorld{t: t, w: b.world, app: b.app, cli: b.cli}.phone("phone", b.app.SelectedProfile())
	phone.watches("bots", map[string]any{"bot": b.bot.ID})
	phone.holds(map[string]any{"harness": "claude", "model": "claude-opus-fake", "effort": "high", "label": "claude-opus-fake · high"}, "attn", "chats", session)
	requireTalked(t, "pick sonnet at medium", pickModel(t, b.app, session, "model-2", "claude-sonnet-fake", "medium"))
	phone.holds("claude-sonnet-fake · medium", "attn", "chats", session, "label")
}

func TestModulesTellAPhoneTheSkillsOfTheBotWhosePageItShows(t *testing.T) {
	b := newWorkerWorld(t)
	setSetting(t, b.app, "phone_access_enabled", "true")
	setSetting(t, b.app, "modules_enabled", "true")
	folder := filepath.Join(b.bot.Folder, "skills", "pay-a-bill")
	if err := os.MkdirAll(folder, 0o755); err != nil {
		t.Fatal(err)
	}
	text := "---\nname: pay-a-bill\ndescription: When a bill arrives\nmetadata:\n  title: Pay a bill\n---\n\nCheck the sum\n"
	if err := os.WriteFile(filepath.Join(folder, "SKILL.md"), []byte(text), 0o644); err != nil {
		t.Fatal(err)
	}

	phone := cardWorld{t: t, w: b.world, app: b.app, cli: b.cli}.phone("phone", b.app.SelectedProfile())
	phone.watches("bots", map[string]any{"bot": b.bot.ID, "tab": "skills"})
	phone.holds([]any{map[string]any{
		"skill": "pay-a-bill", "title": "Pay a bill", "description": "When a bill arrives", "steps": "Check the sum",
		"version": 0.0, "files": []any{},
	}}, "attn", "bots", b.bot.ID, "skills")
	phone.watches("bots", map[string]any{"bot": b.bot.ID, "what": "instructions", "version": 1})
	phone.holds(nil, "attn", "bots", b.bot.ID, "skills")
}

func TestModulesCardOnAPhoneWritesAndRunsItsOwnCommandsAsThePerson(t *testing.T) {
	c := newCardWorld(t)
	phone := c.phone("phone", c.profile)
	phone.watches("desk")

	phone.ended(phone.writes("desk", map[string]any{"n": 1, "list": []any{}}, "inbox", "note"), homegateway.HomeGatewayActionOutcomeOk, "")
	if note := phone.at("desk", "inbox", "note"); !reflect.DeepEqual(note, map[string]any{"n": 1.0, "list": []any{}}) {
		t.Fatalf("when its write was answered the phone held %v, want what it wrote", note)
	}
	phone.ended(phone.writes("desk", 1, "nothing"), homegateway.HomeGatewayActionOutcomeRefused, "nothing")

	reply := func(text string) homegateway.HomeGatewayModuleResult {
		return phone.runs("reply", map[string]any{"text": text}, nil)
	}
	phone.ended(reply("on my way"), homegateway.HomeGatewayActionOutcomeOk, "")
	phone.ended(reply("refuse"), homegateway.HomeGatewayActionOutcomeRefused, "no such chat")
	phone.ended(reply("unsure"), homegateway.HomeGatewayActionOutcomeUnknown, "Telegram did not confirm the send")
	twice := func(run *homegateway.HomeGatewayModuleRun) { run.RunID = "r-twice" }
	for range 2 {
		phone.ended(phone.runs("reply", map[string]any{"text": "once"}, twice), homegateway.HomeGatewayActionOutcomeOk, "")
	}
	if n := callsOf(t, c.calls, "r-twice"); n != 1 {
		t.Fatalf("the program received one run id %d times, want once", n)
	}
	phone.ended(phone.runs("unnamed", map[string]any{}, nil), homegateway.HomeGatewayActionOutcomeRefused, "unnamed")

	stranger := c.phone("stranger", createProfile(c.app, "Side").ID)
	stranger.watches("desk")
	if seen := stranger.told("desk"); !protocol.Deref(seen.Gone) || seen.Source != nil || len(seen.Changes) != 0 {
		t.Fatalf("a phone of another profile got %+v, want the module gone", seen)
	}
	stranger.ended(stranger.writes("desk", 1, "inbox", "theirs"), homegateway.HomeGatewayActionOutcomeRefused, "desk")
	stranger.ended(stranger.runs("reply", map[string]any{"text": "theirs"}, func(run *homegateway.HomeGatewayModuleRun) { run.RunID = "r-stranger" }), homegateway.HomeGatewayActionOutcomeRefused, "desk")
	if n := callsOf(t, c.calls, "r-stranger"); n != 0 {
		t.Fatalf("a phone of another profile ran desk's program %d times", n)
	}

	setSetting(t, c.app, "modules_enabled", "false")
	for gone := phone.told("desk"); !protocol.Deref(gone.Gone); gone = phone.told("desk") {
	}
	phone.ended(reply("too late"), homegateway.HomeGatewayActionOutcomeRefused, "modules_enabled")
}

func TestModulesLetAPhoneReadOnlyTheFilesTheirSurfaceShows(t *testing.T) {
	c := newCardWorld(t)
	picture, secret := c.w.Path("docs", "shot.png"), c.w.Path("docs", "secret.txt")
	content := flatPNG(t, 3, 2)
	writeFileAt(t, picture, content)
	writeFileAt(t, secret, []byte("not shown"))
	c.puts(`["inbox","nodes"]`, string(mustJSON(t, map[string]any{
		"m": map[string]any{"k": "media", "parent": "", "at": "a", "p": map[string]any{"src": picture}},
		"t": map[string]any{"k": "text", "parent": "", "at": "b", "p": map[string]any{"text": secret}},
	})))
	inbox := homegateway.HomeGatewayFileShownBy{Module: protocol.Ptr("desk"), ModuleData: protocol.Ptr("inbox")}

	phone := c.phone("phone", c.profile)
	if read := phone.readFile(phone.opensFile(inbox, picture)); !reflect.DeepEqual(read, content) {
		t.Fatalf("the picture read %d bytes, want its %d", len(read), len(content))
	}
	phone.refusedFile("a path the surface does not show", inbox, secret)
	stranger := c.phone("stranger", createProfile(c.app, "Side").ID)
	stranger.refusedFile("another profile's picture", inbox, picture)
}

func TestModulesLetAPhoneReadTheirPicturesOnlyWhileItShowsTheirCard(t *testing.T) {
	c := newCardWorld(t)
	files := asPerson[protocol.ModuleFilesResult](t, c.cli, "module files", command.ModuleFilesArgs{Module: "desk"}).Path
	content := flatPNG(t, 3, 2)
	writeFileAt(t, filepath.Join(files, "photos", "shot.png"), content)
	outside := filepath.Join(files, "..", "secret.png")
	writeFileAt(t, outside, content)
	if err := os.Symlink(outside, filepath.Join(files, "photos", "link.png")); err != nil {
		t.Fatal(err)
	}
	card := homegateway.HomeGatewayFileShownBy{Module: protocol.Ptr("desk")}

	phone := c.phone("phone", c.profile)
	phone.refusedFile("a picture of a module whose card the phone does not show", card, "photos/shot.png")
	phone.watches("desk")
	phone.told("desk")
	if read := phone.readFile(phone.opensFile(card, "photos/shot.png")); !reflect.DeepEqual(read, content) {
		t.Fatalf("the picture read %d bytes, want its %d", len(read), len(content))
	}
	for _, src := range []string{"photos/gone.png", "photos/link.png", "../secret.png", outside} {
		phone.refusedFile("a src outside the module's files", card, src)
	}
	phone.send(homegateway.HomeGatewayCardUnwatch{Cmd: "card_unwatch", Module: "desk"})
	phone.refusedFile("a picture after the card is gone from view", card, "photos/shot.png")

	stranger := c.phone("stranger", createProfile(c.app, "Side").ID)
	stranger.watches("desk")
	stranger.told("desk")
	stranger.refusedFile("another profile's picture", card, "photos/shot.png")
}

func TestModulesCardOnAPhoneAboutAnAskHasItOnceItIsAnswered(t *testing.T) {
	c := newCardWorld(t)
	asked, err := c.cli.AskOpen("s1", "", cacheAsk, "", t.TempDir())
	if err != nil {
		t.Fatal(err)
	}
	phone, stranger := c.phone("phone", c.profile), c.phone("stranger", createProfile(c.app, "Side").ID)
	for _, on := range []cardPhone{phone, stranger} {
		on.watches("desk", map[string]any{"ask": asked.ID})
		on.told("attn")
	}
	subject := phone.at("attn", "asks", asked.ID, "subject")
	if subject == nil || phone.at("attn", "asks_answered", asked.ID) != nil {
		t.Fatalf("the phone holds %v of attn, want the open ask alone", phone.held["attn"])
	}
	answerAsk(t, c.app, asked.ID)
	phone.holds(subject, "attn", "asks_answered", asked.ID, "subject")
	phone.holds(nil, "attn", "asks", asked.ID)
	if stranger.at("attn", "asks_answered", asked.ID) != nil {
		t.Fatal("a phone of another profile holds the answered ask")
	}
}

func TestModulesCardOnAPhoneRunsAttnsCommandsAsTheDesktopDoesAndNoneOfItsWindows(t *testing.T) {
	gh := mockserver.New()
	t.Cleanup(gh.Close)
	pull := mockserver.MockPR{Repo: "acme/shop", Number: 1, Title: "Add checkout", Role: "reviewer"}
	gh.AddPR(pull)
	t.Setenv("ATTN_MOCK_GH_URL", gh.URL)
	t.Setenv("ATTN_MOCK_GH_TOKEN", "test-token")
	c := newCardWorld(t)
	refreshPRs(t, c.app)
	checkout := prNumbered(t, queryPRs(t, c.cli, ""), 1)
	phone := c.phone("phone", c.profile)
	phone.watches("desk")
	s1 := func(more map[string]any) map[string]any {
		args := map[string]any{"id": "s1"}
		maps.Copy(args, more)
		return args
	}

	fromATimerOnAnOlderPhone := func(run *homegateway.HomeGatewayModuleRun) { run.Unprompted = protocol.Ptr(true) }
	phone.ended(phone.runs("session.rename", s1(map[string]any{"name": "Shop"}), fromATimerOnAnOlderPhone), homegateway.HomeGatewayActionOutcomeOk, "")
	phone.holds("Shop", "attn", "sessions", "s1", "label")
	phone.ended(phone.runs("session.priority", s1(nil), nil), homegateway.HomeGatewayActionOutcomeOk, "")
	phone.holds(true, "attn", "sessions", "s1", "priority")

	approve := map[string]any{"id": checkout.ID}
	if asked := phone.runs("pr.approve", approve, nil); asked.Outcome != nil || asked.Confirm == nil || asked.Confirm.Title != "Approve PR #1?" {
		t.Fatalf("approving from a module's card answered %+v, want the confirm of the desktop", asked)
	}
	if pr := prNumbered(t, queryPRs(t, c.cli, ""), 1); pr.ApprovedByMe {
		t.Fatal("the pull request was approved before the person agreed")
	}
	phone.ended(phone.runs("pr.approve", approve, func(run *homegateway.HomeGatewayModuleRun) { run.Confirmed = protocol.Ptr(true) }), homegateway.HomeGatewayActionOutcomeOk, "")
	phone.holds(true, "attn", "pull_requests", checkout.ID, "approved")

	setMergeableState(gh, "dirty", pull, pull)
	opened := phone.runs("pr.open", map[string]any{"id": checkout.ID}, nil)
	phone.ended(opened, homegateway.HomeGatewayActionOutcomeOk, "")
	if opened.Opens == nil || protocol.Deref(opened.Opens.Url) != checkout.URL {
		t.Fatalf("opening the pull request answered %+v, want its address", opened)
	}
	prFlowAwait(c.app, checkout.ID, func(pr protocol.PR) bool { return protocol.Deref(pr.CIStatus) == "failure" })

	for _, refused := range []struct {
		command string
		args    map[string]any
		reason  string
	}{
		{"desktop.select", map[string]any{}, "desktop app's window"},
		{"session.rename", s1(nil), "pass name"},
		{"session.settle", s1(nil), "owes no turn"},
		{"session.unsnooze", s1(nil), "is not snoozed"},
		{"session.priority", map[string]any{"id": "nobody"}, "no agent nobody"},
		{"crew.start", map[string]any{"member": "nobody"}, "no crew member nobody"},
		{"pr.approve", map[string]any{"id": "github.com:o/r#1"}, "no pull request"},
	} {
		phone.ended(phone.runs(refused.command, refused.args, nil), homegateway.HomeGatewayActionOutcomeRefused, refused.reason)
	}
	stranger := c.phone("stranger", createProfile(c.app, "Side").ID)
	stranger.ended(stranger.runs("session.priority", s1(nil), nil), homegateway.HomeGatewayActionOutcomeRefused, "desk")
}

func TestModulesCardEndsEveryCommandOfAttnThatItRuns(t *testing.T) {
	requireModuleChecker(t)
	gh := mockserver.New()
	t.Cleanup(gh.Close)
	gh.AddPR(mockserver.MockPR{Repo: "acme/shop", Number: 1, Title: "Add checkout", Role: "reviewer"})
	t.Setenv("ATTN_MOCK_GH_URL", gh.URL)
	t.Setenv("ATTN_MOCK_GH_TOKEN", "test-token")
	r := newRoutineWorld(t)
	placeSessions(t, r.world, r.app, r.cli, "s1")
	setSetting(t, r.app, "queue_mode_enabled", "true")
	c := cardWorldIn(t, r.world, r.app, r.cli)
	refreshPRs(t, r.app)
	pull := prNumbered(t, queryPRs(t, r.cli, ""), 1).ID
	routine := r.hourly("Totals", "Add up the day.").ID
	member := createCrew(t, r.cli, "Fern").ID
	seeds := []string{plantSeed(t, r.world, "Add a discount field").ID, plantSeed(t, r.world, "Add a gift card field").ID}
	for _, seed := range seeds {
		runBotAs(t, r.cli, "s1", "seed tend", map[string]any{"seed": seed})
		if _, err := r.cli.WithGardenProfile("", "s1").SeedWait(seed, client.SeedWaitOptions{Note: waitNote, In: "6h", Stay: true}); err != nil {
			t.Fatalf("wait on %s: %v", seed, err)
		}
	}
	phone := c.phone("phone", c.profile)
	phone.watches("desk")

	const ok, refused = homegateway.HomeGatewayActionOutcomeOk, homegateway.HomeGatewayActionOutcomeRefused
	phone.ended(phone.runs("routine.run", map[string]any{"routine": routine}, nil), ok, "")
	r.HeadlessTask().Answer(noWords)
	r.awaitRun(routine, "to end", func(run protocol.RoutineRun) bool { return run.Outcome != nil })
	long := strings.Repeat("n", 500)
	for _, ran := range []struct {
		command string
		args    map[string]any
		outcome homegateway.HomeGatewayActionOutcome
	}{
		{"pr.refresh", nil, ok},
		{"pr.mute", map[string]any{"id": pull}, ok},
		{"pr.muteAuthor", map[string]any{"author": "octo"}, ok},
		{"pr.muteRepo", map[string]any{"repo": "acme/cart"}, ok},
		{"pr.merge", map[string]any{"id": pull}, ok},
		{"seed.resumeHere", map[string]any{"id": seeds[0]}, refused},
		{"seed.wakeNow", map[string]any{"id": seeds[0]}, ok},
		{"seed.cancelWait", map[string]any{"id": seeds[1]}, ok},
		{"whatsNew.dismiss", nil, ok},
		{"chat.model", map[string]any{"id": r.bot.SessionID, "effort": "low"}, ok},
		{"chat.model", map[string]any{"id": r.bot.SessionID, "model": "gpt-6.2-astra", "harness": "nothing"}, refused},
		{"session.rename", map[string]any{"id": "s1", "name": long}, refused},
		{"session.snooze", map[string]any{"id": "s1", "until": "1h"}, ok},
		{"session.unsnooze", map[string]any{"id": "s1"}, ok},
		{"session.cancelCountdown", map[string]any{"id": "s1"}, ok},
		{"session.wait", map[string]any{"id": "s1", "until": "1h"}, refused},
		{"session.phoneNotifications", map[string]any{"id": "s1", "level": "all"}, ok},
		{"session.phoneNotifications", map[string]any{"id": "s1", "level": "default"}, ok},
		{"session.reload", map[string]any{"id": "s1"}, refused},
		{"session.close", map[string]any{"id": "s1"}, ok},
		{"bot.new", map[string]any{"name": "Scribe"}, ok},
		{"bot.new", map[string]any{"name": "Scribe"}, refused},
		{"bot.set", map[string]any{"bot": "Scribe", "description": "Writes"}, ok},
		{"bot.set", map[string]any{"bot": "nobody", "description": "Writes"}, refused},
		{"bot.set", map[string]any{"bot": "Scribe", "description": "Writes well"}, ok},
		{"bot.revert", map[string]any{"bot": "Scribe", "what": "description"}, ok},
		{"bot.revert", map[string]any{"bot": "nobody", "what": "description"}, refused},
		{"routine.new", map[string]any{"bot": r.bot.ID, "name": "Rent", "prompt": "Pay it.", "cron": "0 9 * * *"}, ok},
		{"routine.new", map[string]any{"bot": r.bot.ID, "name": "Tax", "prompt": "Pay it.", "cron": "soon"}, refused},
		{"routine.set", map[string]any{"routine": routine, "name": "Day totals"}, ok},
		{"routine.set", map[string]any{"routine": 999, "name": "Day totals"}, refused},
		{"routine.run", map[string]any{"routine": 999}, refused},
		{"routine.revert", map[string]any{"routine": routine}, ok},
		{"routine.revert", map[string]any{"routine": 999}, refused},
		{"routine.remove", map[string]any{"routine": routine}, ok},
		{"routine.remove", map[string]any{"routine": 999}, refused},
		{"memory.set", map[string]any{"bot": "Scribe", "text": "Vera is six"}, ok},
		{"memory.set", map[string]any{"bot": "Scribe", "fact": 1, "text": "Vera is seven"}, ok},
		{"memory.keep", map[string]any{"bot": "Scribe", "fact": 1}, ok},
		{"memory.revert", map[string]any{"bot": "Scribe", "fact": 1, "version": 2}, ok},
		{"memory.remove", map[string]any{"bot": "Scribe", "fact": 1}, ok},
		{"memory.remove", map[string]any{"bot": "Scribe", "fact": 1}, refused},
		{"skill.new", map[string]any{"bot": "Scribe", "title": "Sum up", "description": "After a call", "steps": "Write it down."}, ok},
		{"skill.set", map[string]any{"bot": "Scribe", "skill": "sum-up", "steps": "Write it down twice."}, ok},
		{"skill.revert", map[string]any{"bot": "Scribe", "skill": "sum-up"}, ok},
		{"skill.remove", map[string]any{"bot": "Scribe", "skill": "sum-up"}, ok},
		{"skill.remove", map[string]any{"bot": "Scribe", "skill": "sum-up"}, refused},
		{"bot.remove", map[string]any{"bot": "Scribe"}, ok},
		{"bot.remove", map[string]any{"bot": "Scribe"}, refused},
		{"crew.start", map[string]any{"member": member}, ok},
		{"crew.close", map[string]any{"member": member}, ok},
	} {
		result := phone.runs(ran.command, ran.args, func(run *homegateway.HomeGatewayModuleRun) { run.Confirmed = protocol.Ptr(true) })
		if protocol.Deref(result.Outcome) != ran.outcome {
			t.Errorf("%s %v ended as %s (%s), want %s", ran.command, ran.args, protocol.Deref(result.Outcome), protocol.Deref(result.Reason), ran.outcome)
		}
	}
}

func runBotAs(t *testing.T, cli *client.Client, session protocol.SessionID, name string, args any) {
	t.Helper()
	var out any
	if err := cli.RunCommand(name, session, args, &out); err != nil {
		t.Fatalf("%s: %v", name, err)
	}
}

func TestModulesPhoneCardKeepsTextWhenHomeRefusesModuleAPI(t *testing.T) {
	c := newCardWorld(t)

	pluginDir := t.TempDir()
	const pluginName = "card-api-kit"
	const modName = "card-api-mod"
	writeCardPlugin := func(api int) {
		t.Helper()
		writeModuleFiles(t, pluginDir, map[string]string{
			"attn-plugin.toml": fmt.Sprintf("name = %q\nversion = \"0.1.0\"\nattn_api_version = 7\ndescription = \"Card API test\"\n\n[[modules]]\nname = %q\npath = \"mod\"\n", pluginName, modName),
			"mod/module.toml":  fmt.Sprintf("name = %q\ntitle = \"Card API\"\napi = %d\n\n[screen.reply]\nplace = \"chat\"\nscript = \"reply.luau\"\n", modName, api),
			"mod/reply.luau":   deskCardScript,
		})
	}

	writeCardPlugin(3)
	pluginsAct(t, c.app, protocol.InstallPluginMessage{Cmd: protocol.CmdInstallPlugin, Source: pluginDir, Link: protocol.Ptr(true)}, "link", pluginName)

	phone := c.phone("phone-connect", c.profile)
	phone.watches(modName)
	initial := phone.told(modName)
	if !protocol.Deref(initial.Gone) || initial.Source != nil {
		t.Fatalf("connect on unsupported api answered %+v, want gone with no source", initial)
	}

	writeCardPlugin(1)
	pluginsAct(t, c.app, protocol.ReloadPluginMessage{Cmd: protocol.CmdReloadPlugin, Name: pluginName}, "reload", pluginName)
	supported := phone.told(modName)
	if protocol.Deref(supported.Gone) || supported.Source == nil {
		t.Fatalf("reload to api 1 answered %+v, want source and not gone", supported)
	}

	writeCardPlugin(3)
	pluginsAct(t, c.app, protocol.ReloadPluginMessage{Cmd: protocol.CmdReloadPlugin, Name: pluginName}, "reload", pluginName)
	refused := phone.told(modName)
	if !protocol.Deref(refused.Gone) || refused.Source != nil {
		t.Fatalf("reload to unsupported api 3 answered %+v, want gone with no source", refused)
	}

	phone2 := c.phone("phone-reconnect", c.profile)
	phone2.watches(modName)
	reconnected := phone2.told(modName)
	if !protocol.Deref(reconnected.Gone) || reconnected.Source != nil {
		t.Fatalf("reconnect on unsupported api answered %+v, want gone with no source", reconnected)
	}
}

func TestModulesPhoneBelowHomeGatewayAPI55KeepsTheTextOfAModuleOfAPI2(t *testing.T) {
	c := newCardWorld(t)
	phoneOfAPI := func(device string, api int) cardPhone {
		phone := cardPhone{testPhone: connectPhone(t, c.w, device, c.profile), held: map[string]map[string]any{}}
		phone.hello(api)
		phone.watches("desk")
		return phone
	}

	old := phoneOfAPI("old", 54)
	if first := old.told("desk"); protocol.Deref(first.Gone) || first.Source == nil {
		t.Fatalf("a phone of api 54 got %+v for a module of API 1, want its source", first)
	}
	writeModuleFiles(t, moduleFolder(t, c.cli, "desk"), map[string]string{"module.toml": "api = 2\n" + deskCardManifest})
	runFolder(t, c.cli, "desk")
	if updated := old.told("desk"); !protocol.Deref(updated.Gone) || updated.Source != nil {
		t.Fatalf("a phone of api 54 got %+v once the module needs API 2, want gone with no source", updated)
	}
	if again := phoneOfAPI("old-again", 54).told("desk"); !protocol.Deref(again.Gone) || again.Source != nil {
		t.Fatalf("a phone of api 54 that connects got %+v for a module of API 2, want gone with no source", again)
	}
	if current := phoneOfAPI("current", 55).told("desk"); protocol.Deref(current.Gone) || current.Source == nil {
		t.Fatalf("a phone of api 55 got %+v for a module of API 2, want its source", current)
	}
}
