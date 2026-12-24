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
in = "window"

[screen.reply]
place  = "chat"
script = "reply.luau"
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
	setSetting(t, app, "phone_access_enabled", "true")
	calls, profile := newDeskModule(t, w, app, cli)
	folder := moduleFolder(t, cli, "desk")
	writeModuleFiles(t, folder, map[string]string{"module.toml": deskCardManifest, "reply.luau": deskCardScript})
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

func TestAPhoneGetsAModulesCardAndDataOnlyWhileItWatchesTheModule(t *testing.T) {
	c := newCardWorld(t)
	c.puts(`["inbox","12"]`, `{"text":"hi","at":[1,2]}`)
	phone, idle := c.phone("phone", c.profile), c.phone("idle", c.profile)

	phone.watches("desk", map[string]any{"chat": "12"})
	first := phone.told("desk")
	if !first.Reset || first.Source == nil || first.Source.Files["reply.luau"] != deskCardScript ||
		!reflect.DeepEqual(first.Source.Screens, []homegateway.HomeGatewayCardScreen{{Name: "reply", Script: protocol.Ptr("reply.luau")}}) ||
		!reflect.DeepEqual(first.Source.LocalData, []homegateway.HomeGatewayModuleLocalData{{Name: "draft", In: "window"}}) {
		t.Fatalf("watching desk answered %+v, want its files, its one chat screen and its window data", first)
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

func TestAPhonesCardWritesAndRunsTheModulesOwnCommandsAsThePerson(t *testing.T) {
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

func TestAPhoneReadsOnlyTheFilesAModulesSurfaceShows(t *testing.T) {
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

func TestAPhoneReadsThePicturesOfAModuleOnlyWhileItShowsACardOfIt(t *testing.T) {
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

func TestAPhonesCardAboutAnAskHasItOnceItIsAnswered(t *testing.T) {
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

func TestAPhonesCardRunsAttnsCommandsAsTheDesktopDoesAndNoneOfItsWindows(t *testing.T) {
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

	phone.ended(phone.runs("session.rename", s1(map[string]any{"name": "Shop"}), nil), homegateway.HomeGatewayActionOutcomeOk, "")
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

	unprompted := func(run *homegateway.HomeGatewayModuleRun) { run.Unprompted = protocol.Ptr(true) }
	for _, refused := range []struct {
		command string
		args    map[string]any
		change  func(*homegateway.HomeGatewayModuleRun)
		reason  string
	}{
		{"desktop.select", map[string]any{}, nil, "desktop app's window"},
		{"session.rename", s1(map[string]any{"name": "Quiet"}), unprompted, "needs a press"},
		{"session.rename", s1(nil), nil, "pass name"},
		{"session.settle", s1(nil), nil, "owes no turn"},
		{"session.unsnooze", s1(nil), nil, "is not snoozed"},
		{"session.priority", map[string]any{"id": "nobody"}, nil, "no agent nobody"},
		{"crew.start", map[string]any{"member": "nobody"}, nil, "no crew member nobody"},
		{"pr.approve", map[string]any{"id": "github.com:o/r#1"}, nil, "no pull request"},
	} {
		phone.ended(phone.runs(refused.command, refused.args, refused.change), homegateway.HomeGatewayActionOutcomeRefused, refused.reason)
	}
	stranger := c.phone("stranger", createProfile(c.app, "Side").ID)
	stranger.ended(stranger.runs("session.priority", s1(nil), nil), homegateway.HomeGatewayActionOutcomeRefused, "desk")
}
