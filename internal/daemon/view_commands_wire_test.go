package daemon_test

import (
	"encoding/json"
	"os"
	"path/filepath"
	"reflect"
	"slices"
	"strconv"
	"strings"
	"testing"
	"testing/synctest"
	"time"

	"github.com/google/uuid"

	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/github/mockserver"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/profiles"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
	"github.com/victorarias/attn/internal/whatsnew"
)

const jobsView = `# Jobs

:::data file="jobs.json"
:::

:::commands
rerun: ./rerun.sh {title} --id={id}
fail: ./fail.sh
note: ./rerun.sh
:::

:::entry note
Write a note
:::

:::list jobs
title: {title}
controls: rerun, fail
:::
`

const shellTitle = "build $(touch pwned) `touch pwned`; rm -rf . && echo \"quoted\" 'single' | cat > pwned *"

const rerunScript = "#!/bin/sh\nprintf '%s\\n' \"$#\" > got.txt\nfor word in \"$@\"; do printf '[%s]\\n' \"$word\" >> got.txt; done\n"

func runViewCommandOn(t *testing.T, app *testworld.Peer, tile protocol.DesktopTileContentMessage, command string, part int, rows ...string) protocol.ViewRunResultMessage {
	t.Helper()
	return requestViewRun(app, protocol.ViewRunMessage{DesktopID: tile.DesktopID, TileID: tile.TileID, Command: command, Part: part, Rows: rows})
}

func requestViewRun(app *testworld.Peer, run protocol.ViewRunMessage) protocol.ViewRunResultMessage {
	requestID := uuid.NewString()
	run.Cmd, run.RequestID = protocol.CmdViewRun, requestID
	return testworld.Request(app, run,
		protocol.EventViewRunResult, func(r protocol.ViewRunResultMessage) bool { return r.RequestID == requestID })
}

func viewCommandPhase(tile protocol.DesktopTileContentMessage, command string) string {
	for _, ran := range tile.ViewCommands {
		if ran.Command == command {
			return strings.TrimSpace(string(ran.Phase) + " " + protocol.Deref(ran.Error))
		}
	}
	return ""
}

func listLine(t *testing.T, view *protocol.ViewDocument) int {
	t.Helper()
	i := slices.IndexFunc(view.Parts, func(p protocol.ViewPart) bool { return p.List != nil })
	if i < 0 {
		t.Fatalf("the view shows no list: %+v", view.Parts)
	}
	return view.Parts[i].Line
}

func TestAViewsOwnCommandRunsFromARowWithEachFieldAsOneArgumentOnlyOnceStarted(t *testing.T) {
	inBubble(t, func(t *testing.T, w *world) {
		app, cli := w.App(), w.Client()
		placeSessions(t, w, app, cli, "s1")
		setSetting(t, app, "views_enabled", "true")
		folder := w.Path("jobs")
		view := filepath.Join(folder, "view.md")
		writeViewFolder(t, folder, map[string]string{
			"view.md":   jobsView,
			"jobs.json": `{"jobs": [{"id": "j1", "title": "lint"}, {"id": "j2", "title": ` + strconv.Quote(shellTitle) + `}]}`,
		})
		for name, script := range map[string]string{"rerun.sh": rerunScript, "fail.sh": "#!/bin/sh\necho 'the runner is gone' >&2\nexit 3\n"} {
			if err := os.WriteFile(filepath.Join(folder, name), []byte(script), 0o755); err != nil {
				t.Fatal(err)
			}
		}

		if _, err := cli.OpenMarkdown(view, "s1"); err != nil {
			t.Fatalf("open: %v", err)
		}
		opened := awaitRunTile(app, view, 0, func(v *protocol.ViewDocument) bool { return len(v.Values) > 0 })
		var names []string
		for _, command := range opened.View.Commands {
			names = append(names, protocol.Deref(command.Name)+" "+string(command.State))
		}
		if want := []string{"rerun waiting", "fail waiting", "note waiting"}; !slices.Equal(names, want) {
			t.Fatalf("the opened view lists commands %q, want %q", names, want)
		}
		part := listLine(t, opened.View)

		refused := runViewCommandOn(t, app, opened, "rerun", part, "j2")
		if refused.Success || !strings.Contains(protocol.Deref(refused.Error), "press r") {
			t.Fatalf("a run before the user started the view's commands answered %+v, want it refused", refused)
		}
		if _, err := os.Stat(filepath.Join(folder, "got.txt")); !os.IsNotExist(err) {
			t.Fatalf("the refused command ran: %v", err)
		}

		synctest.Wait()
		machineHearsOfTheStart := w.PauseAt(pausepoint.ViewStartedTaking)
		mark := len(app.Log())
		startView(app, opened)
		machineHearsOfTheStart.Await()
		started := awaitRunTile(app, view, mark, func(v *protocol.ViewDocument) bool {
			return !slices.ContainsFunc(v.Commands, func(c protocol.ViewRunCommand) bool { return c.State != protocol.ViewRunStateStarted })
		})

		mark = len(app.Log())
		if ran := runViewCommandOn(t, app, started, "rerun", part, "j2"); !ran.Success {
			t.Fatalf("running rerun on the second row: %s", protocol.Deref(ran.Error))
		}
		testworld.AwaitSince(app, mark, protocol.EventDesktopTileContent, func(m protocol.DesktopTileContentMessage) bool {
			return m.Path == view && viewCommandPhase(m, "rerun") == "done"
		})
		machineHearsOfTheStart.Release()
		got, err := os.ReadFile(filepath.Join(folder, "got.txt"))
		if err != nil {
			t.Fatal(err)
		}
		if want := "2\n[" + shellTitle + "]\n[--id=j2]\n"; string(got) != want {
			t.Errorf("the program received\n%s\nwant the title as one argument and the id as another:\n%s", got, want)
		}
		if _, err := os.Stat(filepath.Join(folder, "pwned")); !os.IsNotExist(err) {
			t.Errorf("a shell ran the title: %v", err)
		}

		mark = len(app.Log())
		if ran := runViewCommandOn(t, app, started, "fail", part, "j1"); !ran.Success {
			t.Fatalf("running fail: %s", protocol.Deref(ran.Error))
		}
		testworld.AwaitSince(app, mark, protocol.EventDesktopTileContent, func(m protocol.DesktopTileContentMessage) bool {
			return m.Path == view && viewCommandPhase(m, "fail") == "failed fail exited with status 3: the runner is gone"
		})

		entry := slices.IndexFunc(started.View.Parts, func(p protocol.ViewPart) bool { return p.Entry != nil })
		mark = len(app.Log())
		if ran := requestViewRun(app, protocol.ViewRunMessage{DesktopID: started.DesktopID, TileID: started.TileID, Command: "note", Part: started.View.Parts[entry].Line, Text: protocol.Ptr(shellTitle)}); !ran.Success {
			t.Fatalf("running note from the entry: %s", protocol.Deref(ran.Error))
		}
		testworld.AwaitSince(app, mark, protocol.EventDesktopTileContent, func(m protocol.DesktopTileContentMessage) bool {
			return m.Path == view && viewCommandPhase(m, "note") == "done"
		})
		if got, _ := os.ReadFile(filepath.Join(folder, "got.txt")); string(got) != "1\n["+shellTitle+"]\n" {
			t.Errorf("the entry's program received\n%s\nwant the typed text as its one argument", got)
		}

		gone := runViewCommandOn(t, app, started, "rerun", part, "j9")
		if gone.Success {
			t.Errorf("a run from a row the view does not show answered %+v, want it refused", gone)
		}
	})
}

func TestAViewThatDefinesOneOfAttnsCommandsIsShownTheProblem(t *testing.T) {
	inBubble(t, func(t *testing.T, w *world) {
		app, cli := w.App(), w.Client()
		placeSessions(t, w, app, cli, "s1")
		setSetting(t, app, "views_enabled", "true")
		folder := w.Path("merging")
		view := filepath.Join(folder, "view.md")
		writeViewFolder(t, folder, map[string]string{"view.md": ":::commands\nmerge: ./merge.sh {id}\n:::\n"})

		if _, err := cli.OpenMarkdown(view, "s1"); err != nil {
			t.Fatalf("open: %v", err)
		}
		opened := awaitRunTile(app, view, 0, func(*protocol.ViewDocument) bool { return true })
		if len(opened.View.Problems) != 1 || opened.View.Problems[0].Text != `"merge" is one of attn's commands, so the view cannot define it` {
			t.Errorf("the view's problems are %+v, want merge refused as one of attn's commands", opened.View.Problems)
		}
		if len(opened.View.Commands) != 0 {
			t.Errorf("the view lists commands %+v, want none from a definition with a problem", opened.View.Commands)
		}
	})
}

func sessionsShows(t *testing.T, view *protocol.ViewDocument, field, id string) bool {
	t.Helper()
	raw, shown := viewValues(view)["sessions"]
	if !shown {
		return false
	}
	var set map[string]json.RawMessage
	var rows []struct {
		ID string `json:"id"`
	}
	if json.Unmarshal([]byte(raw), &set) != nil || json.Unmarshal(set[field], &rows) != nil {
		t.Fatalf("the sessions set %s", raw)
	}
	return slices.ContainsFunc(rows, func(r struct {
		ID string `json:"id"`
	}) bool {
		return r.ID == id
	})
}

func listOf(t *testing.T, view *protocol.ViewDocument, field string) int {
	t.Helper()
	var line int
	var find func(parts []protocol.ViewPart)
	find = func(parts []protocol.ViewPart) {
		for _, part := range parts {
			switch {
			case part.List != nil && slices.Equal(part.List.Items.Field, []string{field}):
				line = part.Line
			case part.Each != nil:
				find(part.Each.Blocks)
			}
		}
	}
	find(view.Parts)
	if line == 0 {
		t.Fatalf("the view shows no list of %s: %+v", field, view.Parts)
	}
	return line
}

func TestUnsnoozeOnHomesSessionsWakesTheAgentAndOnlyWhereItApplies(t *testing.T) {
	inBubble(t, func(t *testing.T, w *world) {
		app, cli := w.App(), w.Client()
		placeSessions(t, w, app, cli, "s1")
		setSetting(t, app, "views_enabled", "true")
		profile := app.SelectedProfile()
		if switched := requestSwitchDesktop(app, profile, profiles.HomeDesktopID(profile)); !switched.Success {
			t.Fatalf("going Home: %+v", switched)
		}
		mark := len(app.Log())
		snoozeUntil(app, "s1", time.Now().Add(time.Hour))
		snoozed := testworld.AwaitSince(app, mark, protocol.EventDesktopTileContent, func(m protocol.DesktopTileContentMessage) bool {
			return m.TileID == "tile-view-sessions" && m.View != nil && sessionsShows(t, m.View, "snoozed", "s1")
		})
		part := listOf(t, snoozed.View, "snoozed")

		if ran := runViewCommandOn(t, app, snoozed, "approve", part, "s1"); ran.Success || !strings.Contains(protocol.Deref(ran.Error), "does not apply here") {
			t.Fatalf("approve on a session's row answered %+v, want it refused", ran)
		}
		if ran := runViewCommandOn(t, app, snoozed, "follow", 0); ran.Success || !strings.Contains(protocol.Deref(ran.Error), "the app runs follow") {
			t.Fatalf("follow at the home answered %+v, want it refused", ran)
		}
		mark = len(app.Log())
		if ran := runViewCommandOn(t, app, snoozed, "unsnooze", part, "s1"); !ran.Success {
			t.Fatalf("unsnooze on the snoozed row: %s", protocol.Deref(ran.Error))
		}
		testworld.AwaitSession(app, "s1", func(s protocol.Session) bool { return s.TurnSnoozedUntil == nil })
		testworld.AwaitSince(app, mark, protocol.EventDesktopTileContent, func(m protocol.DesktopTileContentMessage) bool {
			return m.TileID == "tile-view-sessions" && m.View != nil && !sessionsShows(t, m.View, "snoozed", "s1") && viewCommandPhase(m, "unsnooze") == ""
		})
	})
}

type whatsNewRow struct {
	ID       string   `json:"id"`
	Line     string   `json:"line"`
	Commands []string `json:"commands"`
}

func whatsNewShown(t *testing.T, view *protocol.ViewDocument) []whatsNewRow {
	t.Helper()
	var app struct {
		WhatsNew []whatsNewRow `json:"whats_new"`
	}
	if raw, ok := viewValues(view)["app"]; ok {
		if err := json.Unmarshal([]byte(raw), &app); err != nil {
			t.Fatalf("the app set %s: %v", raw, err)
		}
	}
	return app.WhatsNew
}

func TestDismissingWhatsNewOnHomesAttnTileHidesItsLineForThisRelease(t *testing.T) {
	inBubble(t, func(t *testing.T, w *world) {
		app, cli := w.App(), w.Client()
		placeSessions(t, w, app, cli, "s1")
		setSetting(t, app, "views_enabled", "true")
		profile := app.SelectedProfile()
		mark := len(app.Log())
		if switched := requestSwitchDesktop(app, profile, profiles.HomeDesktopID(profile)); !switched.Success {
			t.Fatalf("going Home: %+v", switched)
		}
		shown := testworld.AwaitSince(app, mark, protocol.EventDesktopTileContent, func(m protocol.DesktopTileContentMessage) bool {
			return m.TileID == "tile-view-attn" && m.View != nil && len(whatsNewShown(t, m.View)) == 1
		})
		want := whatsNewRow{ID: whatsnew.Release, Line: whatsnew.Banner, Commands: []string{"whats-new", "dismiss-whats-new"}}
		if got := whatsNewShown(t, shown.View)[0]; !reflect.DeepEqual(got, want) {
			t.Fatalf("the attn tile's what's-new line is %+v, want %+v", got, want)
		}

		mark = len(app.Log())
		if ran := runViewCommandOn(t, app, shown, "dismiss-whats-new", listOf(t, shown.View, "whats_new"), whatsnew.Release); !ran.Success {
			t.Fatalf("dismiss-whats-new on the line: %s", protocol.Deref(ran.Error))
		}
		testworld.AwaitSince(app, mark, protocol.EventDesktopTileContent, func(m protocol.DesktopTileContentMessage) bool {
			return m.TileID == "tile-view-attn" && m.View != nil && len(whatsNewShown(t, m.View)) == 0 && viewCommandPhase(m, "dismiss-whats-new") == ""
		})
	})
}

const pullRequestsView = `:::data attn="pull-requests"
:::

:::list yours
title: {title}
controls: merge
:::

::::each review
:::list rows
title: {title}
group-controls: mute-repo
controls: approve
:::
::::
`

type pullRequestsShown struct {
	Yours []struct {
		ID string `json:"id"`
	} `json:"yours"`
	Review []struct {
		ID   string `json:"id"`
		Rows []struct {
			ID           string `json:"id"`
			Number       int    `json:"number"`
			ApprovedMark string `json:"approved_mark"`
		} `json:"rows"`
	} `json:"review"`
}

func pullRequestsOf(t *testing.T, view *protocol.ViewDocument) pullRequestsShown {
	t.Helper()
	var shown pullRequestsShown
	if raw, ok := viewValues(view)["pull-requests"]; ok {
		if err := json.Unmarshal([]byte(raw), &shown); err != nil {
			t.Fatalf("the pull-requests set %s: %v", raw, err)
		}
	}
	return shown
}

func awaitPhase(app *testworld.Peer, view string, from int, command, phase string) {
	app.T.Helper()
	testworld.AwaitSince(app, from, protocol.EventDesktopTileContent, func(m protocol.DesktopTileContentMessage) bool {
		return m.Path == view && viewCommandPhase(m, command) == phase
	})
}

func TestAPullRequestsViewApprovesMergesAndMutesARepoThroughGitHub(t *testing.T) {
	gh := mockserver.New()
	t.Cleanup(gh.Close)
	gh.Config.SetKeepAlivesEnabled(false)
	gh.AddPR(mockserver.MockPR{Repo: "acme/shop", Number: 1, Title: "Add checkout", Role: "author"})
	gh.AddPR(mockserver.MockPR{Repo: "acme/docs", Number: 2, Title: "Fix typo", Role: "reviewer"})
	gh.AddPR(mockserver.MockPR{Repo: "acme/docs", Number: 3, Title: "Rename the index", ReviewedByMe: true})
	t.Setenv("ATTN_MOCK_GH_URL", gh.URL)
	t.Setenv("ATTN_MOCK_GH_TOKEN", "test-token")
	inBubble(t, func(t *testing.T, w *world) {
		w.finishStartupWork()
		app, cli := w.App(), w.Client()
		placeSessions(t, w, app, cli, "s1")
		setSetting(t, app, "views_enabled", "true")
		folder := w.Path("prs")
		view := filepath.Join(folder, "view.md")
		writeViewFolder(t, folder, map[string]string{"view.md": pullRequestsView})
		if _, err := cli.OpenMarkdown(view, "s1"); err != nil {
			t.Fatalf("open: %v", err)
		}
		shown := awaitRunTile(app, view, 0, func(v *protocol.ViewDocument) bool {
			prs := pullRequestsOf(t, v)
			return len(prs.Yours) == 1 && len(prs.Review) == 1 && len(prs.Review[0].Rows) == 2
		})
		if len(shown.View.Problems) != 0 {
			t.Fatalf("the view has problems: %+v", shown.View.Problems)
		}
		prs := pullRequestsOf(t, shown.View)
		yours, review := listOf(t, shown.View, "yours"), listOf(t, shown.View, "rows")
		repo, reviewed := prs.Review[0].ID, ""
		for _, row := range prs.Review[0].Rows {
			approved := row.Number == 3
			if (row.ApprovedMark == "✓") != approved {
				t.Fatalf("#%d says %q as its approval mark, want ✓ only on the one you approved", row.Number, row.ApprovedMark)
			}
			if !approved {
				reviewed = row.ID
			}
		}

		if ran := runViewCommandOn(t, app, shown, "approve", review, repo); ran.Success || !strings.Contains(protocol.Deref(ran.Error), "does not apply here") {
			t.Fatalf("approve on a repository's group answered %+v, want it refused", ran)
		}
		mark := len(app.Log())
		if ran := runViewCommandOn(t, app, shown, "approve", review, repo, reviewed); !ran.Success {
			t.Fatalf("approve on the review row: %s", protocol.Deref(ran.Error))
		}
		awaitPhase(app, view, mark, "approve", "done")
		if !gh.HasApproveRequest("acme/docs", 2) {
			t.Fatalf("GitHub saw no approval of acme/docs#2: %+v", gh.Requests())
		}
		mark = len(app.Log())
		if ran := runViewCommandOn(t, app, shown, "merge", yours, prs.Yours[0].ID); !ran.Success {
			t.Fatalf("merge on your row: %s", protocol.Deref(ran.Error))
		}
		awaitPhase(app, view, mark, "merge", "done")
		if !gh.HasMergeRequest("acme/shop", 1, "squash") {
			t.Fatalf("GitHub saw no squash merge of acme/shop#1: %+v", gh.Requests())
		}
		mark = len(app.Log())
		if ran := runViewCommandOn(t, app, shown, "mute-repo", review, repo); !ran.Success {
			t.Fatalf("mute-repo on the repository's group: %s", protocol.Deref(ran.Error))
		}
		testworld.AwaitSince(app, mark, protocol.EventDesktopTileContent, func(m protocol.DesktopTileContentMessage) bool {
			return m.Path == view && m.View != nil && len(pullRequestsOf(t, m.View).Review) == 0 && viewCommandPhase(m, "mute-repo") == ""
		})
	})
}

func waitRowsOf(t *testing.T, view *protocol.ViewDocument, field string) []waitRowShown {
	t.Helper()
	raw, shown := viewValues(view)["sessions"]
	if !shown {
		return nil
	}
	var set map[string]json.RawMessage
	var rows []waitRowShown
	if json.Unmarshal([]byte(raw), &set) != nil || json.Unmarshal(set[field], &rows) != nil {
		t.Fatalf("the sessions set %s", raw)
	}
	return rows
}

type waitRowShown struct {
	ID            string   `json:"id"`
	Tender        string   `json:"tender"`
	Next          string   `json:"next"`
	Wakes         string   `json:"wakes"`
	Cause         string   `json:"cause"`
	Said          string   `json:"said"`
	Commands      []string `json:"commands"`
	Mark          string   `json:"mark"`
	ResumeBlocked string   `json:"resume_blocked"`
}

func waitRowFor(t *testing.T, view *protocol.ViewDocument, field, seed string) (waitRowShown, bool) {
	t.Helper()
	rows := waitRowsOf(t, view, field)
	i := slices.IndexFunc(rows, func(r waitRowShown) bool { return r.ID == seed })
	if i < 0 {
		return waitRowShown{}, false
	}
	return rows[i], true
}

func homeSessionsTile(t *testing.T, app *testworld.Peer, mark int, shows func(*protocol.ViewDocument) bool) protocol.DesktopTileContentMessage {
	t.Helper()
	return testworld.AwaitSince(app, mark, protocol.EventDesktopTileContent, func(m protocol.DesktopTileContentMessage) bool {
		return m.TileID == "tile-view-sessions" && m.View != nil && shows(m.View)
	})
}

func waitingTenderOnHome(t *testing.T, w *world) (*protocol.DelegateResult, protocol.DesktopTileContentMessage) {
	t.Helper()
	app, cli := w.App(), w.Client()
	delegated := seedResumeDelegate(t, w, fakeagent.Codex, "api")
	session, seed := string(delegated.SessionID), delegated.SeedID
	w.Launched(session).Prompted()
	if _, err := cli.WithGardenProfile(protocol.Deref(delegated.ProfileID), delegated.SessionID).
		SeedWait(seed, client.SeedWaitOptions{Note: waitNote, In: deadlineBeyondEveryResumeTest, Stay: true}); err != nil {
		t.Fatalf("seed wait: %v", err)
	}
	closePane(app, sessionPane{session: session})
	awaitClosed(app, session)
	setSetting(t, app, "views_enabled", "true")
	profile := app.SelectedProfile()
	mark := len(app.Log())
	if switched := requestSwitchDesktop(app, profile, profiles.HomeDesktopID(profile)); !switched.Success {
		t.Fatalf("going Home: %+v", switched)
	}
	tile := homeSessionsTile(t, app, mark, func(v *protocol.ViewDocument) bool {
		row, shown := waitRowFor(t, v, "waits", seed)
		return shown && row.Wakes == string(protocol.SeedWaitWakesClosedSession)
	})
	row, _ := waitRowFor(t, tile.View, "waits", seed)
	shown, err := cli.WithGardenProfile(protocol.Deref(delegated.ProfileID), "").SeedShow("", seed)
	if err != nil {
		t.Fatalf("seed show: %v", err)
	}
	if tender := shown.Seed.Wait.Tender; tender == nil || tender.Label == "" || row.Tender != tender.Label {
		t.Fatalf("the Waiting row of %s names its tender %q, want the closed session's label from the wait %+v", seed, row.Tender, tender)
	}
	if row.Next != waitNote || !strings.Contains(row.Said, "resumes its closed session") || !slices.Equal(row.Commands, []string{"open", "wake-now", "cancel-wait"}) {
		t.Fatalf("the Waiting row of %s is %+v, want the note, the closed session it resumes, and Wake now and Cancel", seed, row)
	}
	return delegated, tile
}

func TestWakeNowOnHomesWaitingRowResumesTheClosedTenderWithItsNoteAndTheRowEnds(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app, cli := w.App(), w.Client()
	delegated, tile := waitingTenderOnHome(t, w)
	session, seed := string(delegated.SessionID), delegated.SeedID

	mark := len(app.Log())
	if ran := runViewCommandOn(t, app, tile, "wake-now", listOf(t, tile.View, "waits"), seed); !ran.Success {
		t.Fatalf("wake-now on the waiting row: %s", protocol.Deref(ran.Error))
	}
	w.awaitJobsSettled()
	resumed := w.Launched(session)
	if !resumed.Resumed {
		t.Fatalf("Wake now ran %s %q, want it resuming the tender's conversation", resumed.Harness, resumed.Argv)
	}
	if got := resumed.DeliveredPrompt(); !strings.Contains(got, waitNote) {
		t.Fatalf("the tender woken now received %q, want its wait note", got)
	}
	if mail := seedMail(t, cli, session, seed); len(mail) != 1 || protocol.Deref(mail[0].SourceID) != "seed-wait-wake-now" {
		t.Fatalf("the woken tender's seed mailbox holds %+v, want the wake", mail)
	}
	endedBy(t, cli, seed, protocol.SeedWaitEndCauseWakeNow, true)
	ended := homeSessionsTile(t, app, mark, func(v *protocol.ViewDocument) bool {
		_, waiting := waitRowFor(t, v, "waits", seed)
		_, ended := waitRowFor(t, v, "ended_waits", seed)
		return !waiting && ended
	})
	if row, _ := waitRowFor(t, ended.View, "ended_waits", seed); row.Cause != string(protocol.SeedWaitEndCauseWakeNow) || !strings.Contains(row.Said, "Woken now") || !slices.Equal(row.Commands, []string{"open"}) {
		t.Fatalf("the ended row of %s is %+v, want it woken now and only opening the seed", seed, row)
	}
}

func TestCancelOnHomesWaitingRowEndsTheWaitWithoutWakingTheTender(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app, cli := w.App(), w.Client()
	delegated, tile := waitingTenderOnHome(t, w)
	seed := delegated.SeedID

	mark := len(app.Log())
	if ran := runViewCommandOn(t, app, tile, "cancel-wait", listOf(t, tile.View, "waits"), seed); !ran.Success {
		t.Fatalf("cancel-wait on the waiting row: %s", protocol.Deref(ran.Error))
	}
	ended := homeSessionsTile(t, app, mark, func(v *protocol.ViewDocument) bool {
		_, waiting := waitRowFor(t, v, "waits", seed)
		_, ended := waitRowFor(t, v, "ended_waits", seed)
		return !waiting && ended
	})
	endedBy(t, cli, seed, protocol.SeedWaitEndCauseCanceled, false)
	if row, _ := waitRowFor(t, ended.View, "ended_waits", seed); !strings.HasPrefix(row.Said, "Canceled") {
		t.Fatalf("the ended row of %s is %+v, want it canceled", seed, row)
	}
	w.awaitJobsSettled()
	stillClosed(t, cli, delegated, "Cancel")
}

func TestWakeNowOnAWaitWhoseWorktreeIsGoneLeavesItWaitingAndOffersResumeHereAndHandOver(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app := w.App()
	delegated, tile := waitingTenderOnHome(t, w)
	seed := delegated.SeedID
	if err := os.RemoveAll(delegated.Directory); err != nil {
		t.Fatal(err)
	}

	mark := len(app.Log())
	if ran := runViewCommandOn(t, app, tile, "wake-now", listOf(t, tile.View, "waits"), seed); !ran.Success {
		t.Fatalf("wake-now on the waiting row: %s", protocol.Deref(ran.Error))
	}
	reason := "the original directory no longer exists"
	blocked := homeSessionsTile(t, app, mark, func(v *protocol.ViewDocument) bool {
		row, shown := waitRowFor(t, v, "waits", seed)
		return shown && strings.Contains(row.ResumeBlocked, reason)
	})
	row, _ := waitRowFor(t, blocked.View, "waits", seed)
	if row.Mark != "failure" || !strings.Contains(row.Said, "resume blocked: ") || !slices.Equal(row.Commands, []string{"open", "resume-here", "hand-over", "cancel-wait"}) {
		t.Fatalf("the Waiting row of %s after a refused wake is %+v, want it marked, saying the resume is blocked, and offering Resume here, Hand over and Cancel", seed, row)
	}
	stillClosed(t, w.Client(), delegated, "Wake now on a removed worktree")
}

func TestRepeatedWakeNowAfterUnblockingResumesTheWaitingTender(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app, cli := w.App(), w.Client()
	delegated, tile := waitingTenderOnHome(t, w)
	session, seed := string(delegated.SessionID), delegated.SeedID

	setSetting(t, app, "garden.tender_resume", "off")
	firstMark := len(app.Log())
	if ran := runViewCommandOn(t, app, tile, "wake-now", listOf(t, tile.View, "waits"), seed); !ran.Success {
		t.Fatalf("first wake-now under off: %s", protocol.Deref(ran.Error))
	}
	testworld.AwaitSince(app, firstMark, protocol.EventDesktopTileContent, func(m protocol.DesktopTileContentMessage) bool {
		return m.TileID == "tile-view-sessions" && viewCommandPhase(m, "wake-now") == "done"
	})
	stillClosed(t, cli, delegated, "first wake-now under off")

	setSetting(t, app, "garden.tender_resume", "on")
	mark := len(app.Log())
	if ran := runViewCommandOn(t, app, tile, "wake-now", listOf(t, tile.View, "waits"), seed); !ran.Success {
		t.Fatalf("repeated wake-now after turning tender_resume back on: %s", protocol.Deref(ran.Error))
	}
	w.awaitJobsSettled()
	resumed := w.Launched(session)
	if !resumed.Resumed {
		t.Fatalf("repeated Wake now ran %s %q, want it resuming the tender's conversation", resumed.Harness, resumed.Argv)
	}
	if got := resumed.DeliveredPrompt(); !strings.Contains(got, waitNote) {
		t.Fatalf("the tender woken on retry received %q, want its wait note", got)
	}
	if mail := seedMail(t, cli, session, seed); len(mail) != 1 || protocol.Deref(mail[0].SourceID) != "seed-wait-wake-now" {
		t.Fatalf("the woken tender's seed mailbox holds %+v, want the wake-now item", mail)
	}
	endedBy(t, cli, seed, protocol.SeedWaitEndCauseWakeNow, true)
	homeSessionsTile(t, app, mark, func(v *protocol.ViewDocument) bool {
		_, waiting := waitRowFor(t, v, "waits", seed)
		_, ended := waitRowFor(t, v, "ended_waits", seed)
		return !waiting && ended
	})
}

func TestAWaitEndedByItsSeedWitheringStaysUnderEndedWaitsNamedByItsSeed(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app, cli := w.App(), w.Client()
	delegated, _ := waitingTenderOnHome(t, w)
	seed := delegated.SeedID

	mark := len(app.Log())
	if _, err := cli.WithGardenProfile(protocol.Deref(delegated.ProfileID), "").SeedTransition("", seed, "wither", "no longer needed", true, client.SeedTransitionOptions{}); err != nil {
		t.Fatalf("wither %s: %v", seed, err)
	}
	ended := homeSessionsTile(t, app, mark, func(v *protocol.ViewDocument) bool {
		_, waiting := waitRowFor(t, v, "waits", seed)
		_, ended := waitRowFor(t, v, "ended_waits", seed)
		return !waiting && ended
	})
	if row, _ := waitRowFor(t, ended.View, "ended_waits", seed); row.Tender != seed || !strings.HasPrefix(row.Said, "Ended when the seed closed") {
		t.Fatalf("the ended row of %s is %+v, want it named by its seed and ended when the seed closed", seed, row)
	}
}
