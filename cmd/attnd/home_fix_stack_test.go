package main_test

import (
	"os"
	"os/exec"
	"slices"
	"strconv"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func tenderName(tender *protocol.PartyView) string {
	if tender == nil {
		return ""
	}
	return tender.Name
}

func homeFix(t *testing.T, s *testworld.Stack, args ...string) protocol.HomeFixResult {
	t.Helper()
	var fixed protocol.HomeFixResult
	s.Attn(append([]string{"home", "fix", "--json"}, args...)...).JSON(t, &fixed)
	return fixed
}

func TestAMoveThatLeavesTwoClonesBehindHandsThemToAnAgentAsOneSeed(t *testing.T) {
	t.Parallel()
	var checking *testworld.Pause
	h := newNotebookPathsHome(t, func(home *testworld.Stack) { checking = home.PauseAt(pausepoint.HomeMoveChecking) })
	home, outpost := h.home, h.outpost
	api := home.Path("api")
	gitRepo(t, api)
	if out, err := exec.Command("git", "-C", api, "remote", "add", "origin", "https://github.com/alice/api.git").CombinedOutput(); err != nil {
		t.Fatalf("git remote add: %v: %s", err, out)
	}
	deps := strconv.Itoa(applyDirectoryAutomation(t, home, "Deps", api))
	mover := home.Launch(testworld.Invocation{Args: []string{"home", "move", "outpost", "--via", "oldhome", "--json"}})
	checking.Await()
	for _, clone := range []string{h.blog, api} {
		if err := os.RemoveAll(clone); err != nil {
			t.Fatal(err)
		}
	}
	checking.Release()
	h.fileChiefLetter(t, mover)
	if moved := mover.Wait(); moved.Code != 0 {
		t.Fatalf("move: %+v", moved)
	}
	home.AwaitStopped()
	outpost.AwaitStopped()
	chief := outpost.NextLaunch()
	home.Start()
	outpost.Start()
	chief().Prompted()
	app := outpost.App()
	awaitConnected(t, app, role(t, home).MachineID)
	var listed protocol.HomePathsResult
	outpost.Attn("home", "paths", "--json").JSON(t, &listed)
	if len(listed.Paths) != 2 || listed.FixSeed != nil {
		t.Fatalf("the new home lists %+v, want the Writer's clone and Deps' clone and no fix seed", listed)
	}

	t.Run("a member that can't start because its own launch folder is on the list is refused", func(t *testing.T) {
		refused := outpost.Attn("home", "fix", "--crew", "writer")
		if refused.Code == 0 {
			t.Fatalf("home fix --crew writer: %+v", refused)
		}
		requireLines(t, "stderr", refused.Stderr, "writer is closed and can't start until its launch folder "+h.blog+" exists")
	})

	requireStdout(t, outpost.Attn("crew", "create", "Scout", "--agent", "claude"))
	mark := len(app.Log())
	next := outpost.NextLaunch()
	given := homeFix(t, outpost, "--crew", "scout")
	shown := showSeed(t, outpost, "", given.Seed)

	t.Run("home fix --crew plants one seed listing both paths with their remotes and the commands that fix them", func(t *testing.T) {
		requireLines(t, "the fix seed's body", shown.Seed.Body,
			"crew member writer, launch folder: `"+h.blog+"`, a clone of github.com/alice/blog",
			"writer can't start.",
			"Change it with: `attn crew set writer --cwd <folder>`",
			"automation Deps, folder: `"+api+"`, a clone of github.com/alice/api",
			"Deps's runs fail.",
			"Change it with: `attn automation set "+deps+" --path location.path=<folder>`",
			"Run `attn home paths` first and last",
			"Never create an empty folder to clear an entry.")
	})

	t.Run("it gives the seed to that closed member, which starts and is led to the note that hands the seed over", func(t *testing.T) {
		if given.Tender != "Scout" || given.Open || given.SessionID != nil || tenderName(shown.Seed.Tender) != "Scout" {
			t.Fatalf("home fix --crew scout: %+v, the seed's tender %+v", given, shown.Seed.Tender)
		}
		if opening := next().Prompted(); !strings.Contains(opening, given.Seed+" moved: tended") {
			t.Fatalf("Scout started with %q, want the fix seed named as its cause", opening)
		}
		handed := slices.ContainsFunc(shown.Notes, func(note protocol.SeedNote) bool {
			return strings.Contains(note.Body, "The user gave you seed `"+given.Seed+"`")
		})
		if !handed {
			t.Errorf("the seed's log %+v has no note handing it to Scout", shown.Notes)
		}
	})

	t.Run("the home's list and every app name the open fix seed", func(t *testing.T) {
		outpost.Attn("home", "paths", "--json").JSON(t, &listed)
		if protocol.Deref(listed.FixSeed) != given.Seed {
			t.Errorf("attn home paths names fix seed %v, want %s", listed.FixSeed, given.Seed)
		}
		testworld.AwaitSince(app, mark, protocol.EventHomePathsResult, func(m protocol.HomePathsResultMessage) bool {
			return m.RequestID == nil && protocol.Deref(m.FixSeed) == given.Seed
		})
	})

	t.Run("a second home fix while the seed is open names it and hands nothing off", func(t *testing.T) {
		again := homeFix(t, outpost)
		if again.Seed != given.Seed || !again.Open || again.Tender != "Scout" || again.SessionID != nil {
			t.Fatalf("second home fix: %+v, want the open seed %s tended by Scout", again, given.Seed)
		}
		requireStdout(t, outpost.Attn("home", "fix"), given.Seed+" is already open, and Scout is fixing the paths")
	})

	t.Run("once that seed closes, home fix without a member plants another and starts a new agent on the home with it", func(t *testing.T) {
		requireStdout(t, outpost.Attn("seed", "wither", given.Seed, "--force", "-m", "Scout is busy"))
		saveDelegationPreferences(t, app, protocol.DelegationPreferences{Enabled: true, Roles: []protocol.DelegationRole{},
			Fallback: protocol.DelegationFallback{Selection: protocol.DelegationSelection{Harness: "claude"}}})
		started := homeFix(t, outpost)
		if started.Seed == given.Seed || started.Open || started.SessionID == nil {
			t.Fatalf("home fix after the wither: %+v", started)
		}
		outpost.Launched(string(*started.SessionID)).Prompted()
		if tender := showSeed(t, outpost, "", started.Seed).Seed.Tender; tender == nil || protocol.Deref(tender.SessionID) != *started.SessionID {
			t.Errorf("the new seed's tender is %+v, want the new agent %s", tender, *started.SessionID)
		}

		t.Run("once that agent's session closes, home fix hands the same seed to another agent", func(t *testing.T) {
			testworld.Request(app, protocol.UnregisterMessage{Cmd: protocol.CmdUnregister, ID: *started.SessionID}, protocol.EventSessionCloseResult,
				func(r protocol.SessionCloseResultMessage) bool { return r.SessionID == *started.SessionID })
			again := homeFix(t, outpost)
			if again.Seed != started.Seed || again.Open || again.SessionID == nil || *again.SessionID == *started.SessionID {
				t.Fatalf("home fix after the agent closed: %+v, want seed %s handed to a new agent", again, started.Seed)
			}
			outpost.Launched(string(*again.SessionID)).Prompted()
		})
	})
}

func TestEachProfilesAppListsAndHandsOffOnlyThatProfilesPaths(t *testing.T) {
	t.Parallel()
	s := testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude))
	s.Start()
	app := s.App()
	shop, notes := s.Path("shop"), s.Path("notes")
	for _, dir := range []string{shop, notes} {
		if err := os.MkdirAll(dir, 0o755); err != nil {
			t.Fatal(err)
		}
	}
	applyDirectoryAutomation(t, s, "Shop", shop)
	created := testworld.Request(app, protocol.ProfileCreateMessage{Cmd: protocol.CmdProfileCreate, RequestID: "side", Name: "Side"}, protocol.EventProfileActionResult, func(r protocol.ProfileActionResultMessage) bool { return r.RequestID == "side" })
	if !created.Success || created.Profile == nil {
		t.Fatalf("create Side: %+v", created)
	}
	applyDirectoryAutomation(t, s, "Notes", notes, "--profile", "Side")
	sideApp := s.AppOn(created.Profile.ID)
	for _, dir := range []string{shop, notes} {
		if err := os.RemoveAll(dir); err != nil {
			t.Fatal(err)
		}
	}
	folders := func(paths []protocol.HomePath) []string {
		listed := make([]string, len(paths))
		for i, path := range paths {
			listed[i] = path.Path
		}
		return listed
	}
	asked := func(peer *testworld.Peer, id string) []protocol.HomePath {
		return testworld.Request(peer, protocol.HomePathsMessage{Cmd: protocol.CmdHomePaths, RequestID: protocol.Ptr(id)},
			protocol.EventHomePathsResult, func(m protocol.HomePathsResultMessage) bool { return protocol.Deref(m.RequestID) == id }).Paths
	}
	shown := asked(sideApp, "side")

	t.Run("each app lists only its own profile's missing folder", func(t *testing.T) {
		if got := folders(asked(app, "default")); !slices.Equal(got, []string{shop}) {
			t.Errorf("the Default app lists %q, want only Shop's folder %q", got, shop)
		}
		if got := folders(shown); !slices.Equal(got, []string{notes}) {
			t.Errorf("the Side app lists %q, want only Notes' folder %q", got, notes)
		}
	})

	saveDelegationPreferences(t, sideApp, protocol.DelegationPreferences{Enabled: true, Roles: []protocol.DelegationRole{},
		Fallback: protocol.DelegationFallback{Selection: protocol.DelegationSelection{Harness: "claude"}}})
	defaultMark, sideMark := len(app.Log()), len(sideApp.Log())
	fixed := testworld.Request(sideApp, protocol.HomeFixMessage{Cmd: protocol.CmdHomeFix, RequestID: "fix"}, protocol.EventHomeFixResult,
		func(m protocol.HomeFixResultMessage) bool { return m.RequestID == "fix" })
	if !fixed.Success || fixed.Result == nil || fixed.Result.SessionID == nil {
		t.Fatalf("Fix with an agent from the Side app: %+v", fixed)
	}
	s.LaunchedCarrying(sideApp.Terminal(string(*fixed.Result.SessionID))).Prompted()
	seed := fixed.Result.Seed

	t.Run("Fix with an agent hands off exactly the rows that app was shown", func(t *testing.T) {
		var handed protocol.SeedShowResult
		s.Attn("seed", "show", seed, "--json", "--profile", "Side").JSON(t, &handed)
		for _, path := range shown {
			if !strings.Contains(handed.Seed.Body, "`"+path.Path+"`") {
				t.Errorf("the fix seed's body leaves out %s, which the Side app showed:\n%s", path.Path, handed.Seed.Body)
			}
		}
		if strings.Contains(handed.Seed.Body, shop) {
			t.Errorf("the fix seed's body hands off the Default profile's %s:\n%s", shop, handed.Seed.Body)
		}
	})

	t.Run("the list pushed after the hand-off gives each app its own rows, and only Side's names the fix seed", func(t *testing.T) {
		side := testworld.AwaitSince(sideApp, sideMark, protocol.EventHomePathsResult, func(m protocol.HomePathsResultMessage) bool {
			return m.RequestID == nil && protocol.Deref(m.FixSeed) == seed
		})
		if got := folders(side.Paths); !slices.Equal(got, []string{notes}) {
			t.Errorf("the Side app is pushed %q, want only %q", got, notes)
		}
		pushed := testworld.AwaitSince(app, defaultMark, protocol.EventHomePathsResult, func(m protocol.HomePathsResultMessage) bool {
			return m.RequestID == nil && slices.ContainsFunc(m.Paths, func(p protocol.HomePath) bool { return p.Path == shop })
		})
		if got := folders(pushed.Paths); !slices.Equal(got, []string{shop}) || pushed.FixSeed != nil {
			t.Errorf("the Default app is pushed %q with fix seed %v, want only %q and no fix seed", got, pushed.FixSeed, shop)
		}
	})
}
