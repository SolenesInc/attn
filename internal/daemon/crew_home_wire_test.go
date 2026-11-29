package daemon_test

import (
	"encoding/json"
	"fmt"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/crew"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
	"github.com/victorarias/attn/internal/toolhome"
)

func notebookCrewHome(w *world, folder string) string {
	return filepath.Join(w.Dir, "notebook", crew.HomesDirName, folder)
}

func moveCrewHome(t *testing.T, w *world, member string) *protocol.CrewMoveHomeResult {
	t.Helper()
	moved, err := w.Client().CrewMoveHome(member)
	if err != nil {
		t.Fatalf("move %s's home: %v", member, err)
	}
	return moved
}

func TestLegacyHomesMoveOnlyOnRequestAndNotebookRenamesMoveTheWholeHome(t *testing.T) {
	w := newCrewWorld(t, fakeagent.Claude)
	cli := w.Client()
	before := crewRosterMember(t, cli, "keel")
	nested := writeCrewHomeFile(t, w, "keel", "notes/private.txt", "Everything travels.\n")
	if err := os.Chmod(nested, 0o600); err != nil {
		t.Fatal(err)
	}
	if err := os.Symlink("private.txt", filepath.Join(filepath.Dir(nested), "link")); err != nil {
		t.Fatal(err)
	}
	setCrew(t, cli, "Keel", protocol.CrewSetMessage{Cwd: protocol.Ptr(filepath.Dir(nested)), AwarenessDirs: []string{filepath.Dir(nested)}})
	w.restart()
	cli = w.Client()
	if got := crewRosterMember(t, cli, "keel"); got.HomeDir != before.HomeDir {
		t.Fatalf("legacy home moved at startup: %+v", got)
	}
	awake := startCrew(t, cli, "Keel", "")
	run := w.Launched(string(awake.SessionID))
	run.Prompted()
	run.Reply("Ready. <!-- attn:state=idle -->")
	_, err := cli.CrewMoveHome("Keel")
	crewErrorContains(t, err, "Keel is in session", "attn crew close Keel")
	crewHandoff(t, cli, string(awake.SessionID), "A letter that moves with me.", false)

	moved := moveCrewHome(t, w, "Keel")
	if moved.Member.HomeDir != notebookCrewHome(w, "keel") || moved.PreviousHome != before.HomeDir {
		t.Fatalf("move: %+v", moved)
	}
	_, err = cli.CrewMoveHome("Keel")
	crewErrorContains(t, err, "already in its profile's Notebook", moved.Member.HomeDir)
	app := w.App()
	read := fsAskRead(app, "", "crew/keel/CHARTER.md")
	if !read.Success || read.Result == nil || !strings.Contains(read.Result.Content, "What I care about.") {
		t.Fatalf("the moved charter in the Notebook: %+v", read)
	}
	openCharter, err := os.OpenFile(moved.Member.CharterPath, os.O_WRONLY, 0)
	if err != nil {
		t.Fatal(err)
	}
	defer openCharter.Close()

	renamed, err := cli.CrewRename("Keel", "Keeper")
	if err != nil {
		t.Fatal(err)
	}
	if protocol.Deref(renamed.HomeDir) != notebookCrewHome(w, "keeper") {
		t.Fatalf("rename result: %+v", renamed)
	}
	edit := "# An edit through an already open file.\n"
	if _, err := openCharter.WriteAt([]byte(edit), 0); err != nil {
		t.Fatal(err)
	}
	if raw, err := os.ReadFile(filepath.Join(notebookCrewHome(w, "keeper"), crew.CharterFileName)); err != nil || !strings.HasPrefix(string(raw), edit) {
		t.Fatalf("the move lost an edit through an open file: %q %v", raw, err)
	}
	stale := fsAskWrite(app, "", "crew/keel/CHARTER.md", "An edit from a tab opened before the rename.\n", read.Result.Hash)
	if !stale.Success || stale.Result == nil || !stale.Result.Conflict {
		t.Fatalf("a save to the old folder should conflict: %+v", stale)
	}
	if _, err := os.Stat(moved.Member.HomeDir); !os.IsNotExist(err) {
		t.Fatalf("a save to the old folder recreated it: %v", err)
	}
	after := crewRosterMember(t, cli, "keel")
	notes := filepath.Join(after.HomeDir, "notes")
	if after.Name != "Keeper" || after.HomeDir != notebookCrewHome(w, "keeper") || after.CharterPath != filepath.Join(after.HomeDir, crew.CharterFileName) || protocol.Deref(after.Cwd) != notes || len(after.AwarenessDirs) != 1 || after.AwarenessDirs[0] != notes {
		t.Fatalf("rename: %+v", after)
	}
	if _, err := os.Stat(before.HomeDir); !os.IsNotExist(err) {
		t.Fatalf("the legacy home remains: %v", err)
	}
	if info, err := os.Stat(filepath.Join(notes, "private.txt")); err != nil || info.Mode().Perm() != 0o600 {
		t.Fatalf("file mode: %v %v", info, err)
	}
	if link, err := os.Readlink(filepath.Join(notes, "link")); err != nil || link != "private.txt" {
		t.Fatalf("link: %q %v", link, err)
	}
	if _, err := cli.CrewRename("Keeper", "KEEPER"); err != nil {
		t.Fatal(err)
	}
	if got := crewRosterMember(t, cli, "keel"); got.HomeDir != after.HomeDir {
		t.Fatalf("a case-only rename moved the home: %+v", got)
	}

	w.restart()
	cli = w.Client()
	if got := crewRosterMember(t, cli, "keel"); got.HomeDir != after.HomeDir {
		t.Fatalf("home after restart: %+v", got)
	}
	wake := startCrew(t, cli, "Keeper", "")
	w.Launched(string(wake.SessionID))
	if session := queriedSession(t, cli, string(wake.SessionID)); session.Directory != notes {
		t.Fatalf("launch directory after the move: %s", session.Directory)
	}
	prime, err := cli.CrewPrime(wake.SessionID)
	if err != nil || !strings.Contains(protocol.Deref(prime.Guidance), "A letter that moves with me.") {
		t.Fatalf("moved letters: %+v %v", prime, err)
	}
}

func TestAMovedHomeTakesTheNextFreeFolderInTheProfilesNotebook(t *testing.T) {
	w := newCrewWorld(t)
	app, cli := w.App(), w.Client()
	root := w.Path("own-notebook")
	setSetting(t, app, "notebook.root", root)
	if err := os.MkdirAll(filepath.Join(root, crew.HomesDirName, "keel"), 0o755); err != nil {
		t.Fatal(err)
	}
	moved := moveCrewHome(t, w, "Keel")
	home := filepath.Join(root, crew.HomesDirName, "keel-2")
	if moved.Member.HomeDir != home {
		t.Fatalf("move into a taken folder: %+v", moved)
	}
	next := w.Path("next-notebook")
	setSetting(t, app, "notebook.root", next)
	if got := crewRosterMember(t, cli, "keel"); got.HomeDir != home {
		t.Fatalf("changing the Notebook folder moved the home: %+v", got)
	}
	read := testworld.Request(app, protocol.CrewCharterGetMessage{Cmd: protocol.CmdCrewCharterGet, Member: "Keel", RequestID: protocol.Ptr("repointed")}, protocol.EventCrewCharterGetResult, func(r protocol.CrewCharterGetResultMessage) bool { return r.RequestID == "repointed" })
	if !read.Success || read.Charter == nil || !strings.Contains(read.Charter.Content, "What I care about.") {
		t.Fatalf("charter after repointing the Notebook: %+v", read)
	}

	followed := moveCrewHome(t, w, "Keel")
	if followed.Member.HomeDir != filepath.Join(next, crew.HomesDirName, "keel") || followed.PreviousHome != home {
		t.Fatalf("move-home into the new Notebook: %+v", followed)
	}
	if read := fsAskRead(app, "", "crew/keel/CHARTER.md"); !read.Success || read.Result == nil || !strings.Contains(read.Result.Content, "What I care about.") {
		t.Fatalf("the charter in the new Notebook: %+v", read)
	}
	if _, err := os.Stat(home); !os.IsNotExist(err) {
		t.Fatalf("the home stayed in the old Notebook: %v", err)
	}
	_, err := cli.CrewMoveHome("Keel")
	crewErrorContains(t, err, "already in its profile's Notebook", followed.Member.HomeDir)
}

func TestCrewRenameFailureKeepsTheOriginalHomeAndRecord(t *testing.T) {
	w := newCrewWorld(t)
	cli := w.Client()
	before := moveCrewHome(t, w, "Keel").Member
	moveCrewHome(t, w, "Trellis")
	charter, err := os.ReadFile(before.CharterPath)
	if err != nil {
		t.Fatal(err)
	}
	file := filepath.Join(before.HomeDir, "notes.txt")
	if err := os.WriteFile(file, []byte("Do not lose this.\n"), 0o600); err != nil {
		t.Fatal(err)
	}
	_, err = cli.CrewRename("Keel", "Trellis")
	crewErrorContains(t, err, "already taken")
	after := crewRosterMember(t, cli, "keel")
	if after.Name != before.Name || after.HomeDir != before.HomeDir || after.CharterPath != before.CharterPath {
		t.Fatalf("a failed rename changed the member: before=%+v after=%+v", before, after)
	}
	for path, expected := range map[string]string{file: "Do not lose this.\n", before.CharterPath: string(charter)} {
		if raw, err := os.ReadFile(path); err != nil || string(raw) != expected {
			t.Fatalf("file after a failed rename %s: %q %v", path, raw, err)
		}
	}
	if _, err := os.Stat(notebookCrewHome(w, "trellis-2")); !os.IsNotExist(err) {
		t.Fatalf("a failed rename left its destination: %v", err)
	}
}

func TestAnUnavailableNotebookHomeStopsOnlyItsMember(t *testing.T) {
	w := newCrewWorld(t, fakeagent.Claude)
	app, cli := w.App(), w.Client()
	member := moveCrewHome(t, w, "Keel").Member
	aside := member.HomeDir + "-aside"
	if err := os.Rename(member.HomeDir, aside); err != nil {
		t.Fatal(err)
	}
	if got, want := rosterIDs(crewRoster(t, cli)), []string{"alder", "chief", "keel", "trellis"}; !slices.Equal(got, want) {
		t.Fatalf("an unavailable home changed the roster to %v, want %v", got, want)
	}
	read := testworld.Request(app, protocol.CrewCharterGetMessage{Cmd: protocol.CmdCrewCharterGet, Member: "Keel", RequestID: protocol.Ptr("missing-home")}, protocol.EventCrewCharterGetResult, func(r protocol.CrewCharterGetResultMessage) bool { return r.RequestID == "missing-home" })
	if read.Success || !strings.Contains(protocol.Deref(read.Error), member.HomeDir) {
		t.Fatalf("charter of a member whose home is unavailable: %+v", read)
	}
	_, err := crewStartFrom(t, cli, "Keel", "")
	crewErrorContains(t, err, member.HomeDir, "unavailable")
	w.Launched(string(startCrew(t, cli, "Trellis", "").SessionID))
	if _, err := os.Stat(member.HomeDir); !os.IsNotExist(err) {
		t.Fatalf("the unavailable home was recreated: %v", err)
	}
	if err := os.Rename(aside, member.HomeDir); err != nil {
		t.Fatal(err)
	}
	w.Launched(string(startCrew(t, cli, "Keel", "").SessionID))
}

func TestAMemberWithANotebookHomeKeepsItsProfile(t *testing.T) {
	w := newCrewWorld(t)
	app := w.App()
	original := app.SelectedProfile()
	moved := moveCrewHome(t, w, "Keel")
	createProfile(app, "Keep")
	for _, member := range []string{"alder", "trellis"} {
		if err := os.RemoveAll(crewHome(w, member)); err != nil {
			t.Fatal(err)
		}
	}
	remove := func() protocol.ProfileActionResultMessage {
		var revision int
		for _, profile := range w.AppOn(original).Initial.Profiles {
			if profile.ID == original {
				revision = profile.Revision
			}
		}
		return profileRequest(app, protocol.ProfileDeleteMessage{Cmd: protocol.CmdProfileDelete, RequestID: "delete-notebook-crew-profile", ProfileID: original, ExpectedRevision: revision}, "delete-notebook-crew-profile")
	}
	if refused := remove(); refused.Success || !strings.Contains(protocol.Deref(refused.Error), "1 crew members") {
		t.Fatalf("profile with a Notebook crew member: %+v", refused)
	}
	if err := os.RemoveAll(moved.Member.HomeDir); err != nil {
		t.Fatal(err)
	}
	if deleted := remove(); !deleted.Success {
		t.Fatalf("profile after removing the Notebook home: %+v", deleted)
	}
}

func TestCreatedMembersLiveInTheirProfilesNotebook(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app, cli := w.App(), w.Client()
	keel := createCrew(t, cli, "Keel")
	if keel.HomeDir != notebookCrewHome(w, "keel") || keel.CharterPath != filepath.Join(keel.HomeDir, crew.CharterFileName) {
		t.Fatalf("created home: %+v", keel)
	}
	if read := fsAskRead(app, "", "crew/keel/CHARTER.md"); !read.Success || read.Result == nil || read.Result.Content != "" {
		t.Fatalf("the new charter in the Notebook: %+v", read)
	}
	wake := startCrew(t, cli, "Keel", "")
	w.Launched(string(wake.SessionID))
	if session := queriedSession(t, cli, string(wake.SessionID)); session.Directory != keel.HomeDir {
		t.Fatalf("launch directory: %s", session.Directory)
	}

	shared := createProfile(app, "Shared")
	sharedKeel := createCrew(t, w.Client().WithGardenProfile(shared.ID, ""), "Keel")
	if sharedKeel.HomeDir != notebookCrewHome(w, "keel-2") {
		t.Fatalf("a second Keel in the same Notebook: %+v", sharedKeel)
	}
	own := createProfile(app, "Own")
	root := w.Path("own-notebook")
	setSetting(t, w.AppOn(own.ID), "notebook.root", root)
	ownKeel := createCrew(t, w.Client().WithGardenProfile(own.ID, ""), "Keel")
	if ownKeel.HomeDir != filepath.Join(root, crew.HomesDirName, "keel") {
		t.Fatalf("a Keel in a profile with its own Notebook: %+v", ownKeel)
	}
}

func TestClosedCrewConversationsResumeFromAMovedOrRenamedHome(t *testing.T) {
	for _, relocation := range []string{"move", "rename", "rename while awake"} {
		t.Run(relocation, func(t *testing.T) {
			w := newCrewWorld(t, fakeagent.Claude)
			cli := w.Client()
			if relocation != "move" {
				moveCrewHome(t, w, "Keel")
			}
			home := crewRosterMember(t, cli, "keel").HomeDir
			atHome := closeAfterASession(t, w, "Keel")
			notes := filepath.Join(home, "notes")
			if err := os.MkdirAll(notes, 0o755); err != nil {
				t.Fatal(err)
			}
			setCrew(t, cli, "Keel", protocol.CrewSetMessage{Cwd: protocol.Ptr(notes)})
			inNotes := closeAfterASession(t, w, "Keel")

			switch relocation {
			case "move":
				moveCrewHome(t, w, "Keel")
			case "rename":
				if _, err := cli.CrewRename("Keel", "Keeper"); err != nil {
					t.Fatal(err)
				}
			case "rename while awake":
				day := startCrew(t, cli, "Keel", "")
				w.Launched(string(day.SessionID)).Prompted()
				if _, err := cli.CrewRename("Keel", "Keeper"); err != nil {
					t.Fatal(err)
				}
				crewHandoff(t, cli, string(day.SessionID), "Renamed today.", false)
				closeAfterASession(t, w, "Keeper")
			}
			moved := crewRosterMember(t, cli, "keel").HomeDir
			if moved == home {
				t.Fatalf("the %s left the home at %s", relocation, home)
			}
			for directory, day := range map[string]*fakeagent.Run{moved: atHome, filepath.Join(moved, "notes"): inNotes} {
				reopened, err := cli.SessionReopen(client.SessionReopenOptions{SessionID: protocol.SessionID(day.SessionID)})
				if err != nil {
					t.Fatalf("resume %s after the %s: %v", day.SessionID, relocation, err)
				}
				if reopened.Directory != directory {
					t.Fatalf("resumed %s in %s, want %s", day.SessionID, reopened.Directory, directory)
				}
				if resumed := w.Launched(day.SessionID); !resumed.Resumed || resumed.ConversationID != day.ConversationID {
					t.Fatalf("resume after the %s started %+v, want conversation %s", relocation, resumed, day.ConversationID)
				}
				crewHandoff(t, cli, day.SessionID, "Back to sleep.", false)
			}
		})
	}
}

func closeAfterASession(t *testing.T, w *world, member string) *fakeagent.Run {
	t.Helper()
	cli := w.Client()
	day := startCrew(t, cli, member, "")
	run := w.Launched(string(day.SessionID))
	run.Prompted()
	run.Reply("A day worth keeping. <!-- attn:state=idle -->")
	crewHandoff(t, cli, string(day.SessionID), "Resume this conversation later.", false)
	return run
}

func repointCrewHome(cli *client.Client, member, home string) (*protocol.CrewMember, error) {
	return cli.CrewSetMessage(protocol.CrewSetMessage{Member: member, Home: protocol.Ptr(home)})
}

func TestAHomeMovedAwayIsRepointedAndStartsThere(t *testing.T) {
	w := newCrewWorld(t, fakeagent.Claude)
	cli := w.Client()
	home := moveCrewHome(t, w, "Keel").Member.HomeDir
	notes := filepath.Join(home, "notes")
	if err := os.MkdirAll(notes, 0o755); err != nil {
		t.Fatal(err)
	}
	setCrew(t, cli, "Keel", protocol.CrewSetMessage{Cwd: protocol.Ptr(notes), AwarenessDirs: []string{notes}})
	day := closeAfterASession(t, w, "Keel")

	tidied := w.Path("tidied")
	if err := os.MkdirAll(tidied, 0o755); err != nil {
		t.Fatal(err)
	}
	aside := filepath.Join(tidied, "keel-old")
	if err := os.Rename(home, aside); err != nil {
		t.Fatal(err)
	}
	_, err := crewStartFrom(t, cli, "Keel", "")
	crewErrorContains(t, err, home, "unavailable")

	empty := w.Path("empty")
	if err := os.MkdirAll(empty, 0o755); err != nil {
		t.Fatal(err)
	}
	_, err = repointCrewHome(cli, "Keel", empty)
	crewErrorContains(t, err, empty, "has no CHARTER.md")
	_, err = cli.CrewSetMessage(protocol.CrewSetMessage{Member: "Keel", Home: protocol.Ptr(aside), Model: protocol.Ptr("claude-sonnet-fake")})
	crewErrorContains(t, err, "--home is a change of its own")
	if got := crewRosterMember(t, cli, "keel"); got.HomeDir != home {
		t.Fatalf("a refused --home changed the member: %+v", got)
	}
	_, err = repointCrewHome(cli, "Keel", notebookCrewHome(w, "alder-missing"))
	crewErrorContains(t, err, notebookCrewHome(w, "alder-missing"), "not there")

	repointed, err := repointCrewHome(cli, "Keel", aside)
	if err != nil {
		t.Fatal(err)
	}
	named := filepath.Join(tidied, "keel")
	movedNotes := filepath.Join(named, "notes")
	if got := repointed; got.HomeDir != named || protocol.Deref(got.Cwd) != movedNotes || len(got.AwarenessDirs) != 1 || got.AwarenessDirs[0] != movedNotes {
		t.Fatalf("repointed member: %+v", got)
	}
	if _, err := os.Stat(aside); !os.IsNotExist(err) {
		t.Fatalf("the repointed folder kept its old name: %v", err)
	}

	reopened, err := cli.SessionReopen(client.SessionReopenOptions{SessionID: protocol.SessionID(day.SessionID)})
	if err != nil || reopened.Directory != movedNotes {
		t.Fatalf("a closed session after the repoint: %+v %v", reopened, err)
	}
	if resumed := w.Launched(day.SessionID); !resumed.Resumed || resumed.ConversationID != day.ConversationID {
		t.Fatalf("resume after the repoint started %+v", resumed)
	}

	wake := startCrew(t, cli, "Keel", "")
	if !wake.AlreadyInSession || string(wake.SessionID) != day.SessionID {
		t.Fatalf("wake after the resume = %+v, want Keel awake in the resumed session %s", wake, day.SessionID)
	}
	if session := queriedSession(t, cli, string(wake.SessionID)); session.Directory != movedNotes {
		t.Fatalf("launch directory after the repoint: %s", session.Directory)
	}
	prime, err := cli.CrewPrime(wake.SessionID)
	if err != nil || !strings.Contains(protocol.Deref(prime.Guidance), "Resume this conversation later.") {
		t.Fatalf("letters after the repoint: %+v %v", prime, err)
	}
	_, err = repointCrewHome(cli, "Keel", home)
	crewErrorContains(t, err, "Keel is in session", "attn crew close Keel")
}

func TestAMemberInSessionWhoseHomeIsMissingIsRepointedAndHandsOff(t *testing.T) {
	w := newCrewWorld(t, fakeagent.Claude)
	cli := w.Client()
	home := moveCrewHome(t, w, "Keel").Member.HomeDir
	awake := startCrew(t, cli, "Keel", "")
	run := w.Launched(string(awake.SessionID))
	run.Prompted()
	run.Reply("Ready. <!-- attn:state=idle -->")

	_, err := repointCrewHome(cli, "Keel", home)
	crewErrorContains(t, err, "Keel is in session", "attn crew close Keel")

	aside := filepath.Join(w.Path("tidied"), "keel-old")
	if err := os.MkdirAll(filepath.Dir(aside), 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.Rename(home, aside); err != nil {
		t.Fatal(err)
	}
	if _, err := cli.CrewHandoff(awake.SessionID, "Written from a missing home.", false); err == nil {
		t.Fatal("a handoff from a member whose home is missing succeeded")
	}
	repointed, err := repointCrewHome(cli, "Keel", aside)
	if err != nil || repointed.HomeDir != aside {
		t.Fatalf("repoint of a member in session with a missing home: %+v %v", repointed, err)
	}
	crewHandoff(t, cli, string(awake.SessionID), "Written from the repointed home.", false)
	letters, err := os.ReadDir(filepath.Join(aside, crew.HandoffsDirName))
	if err != nil || len(letters) == 0 {
		t.Fatalf("letters in the repointed home: %v %v", letters, err)
	}
	if got := crewRosterMember(t, cli, "keel"); got.BindingSession != nil {
		t.Fatalf("Keel still in session after its handoff: %+v", got)
	}
}

func TestARepointBringsAHomeBackIntoTheDataFolder(t *testing.T) {
	w := newCrewWorld(t, fakeagent.Claude)
	cli := w.Client()
	dataHome := crewHome(w, "keel")
	notebook := moveCrewHome(t, w, "Keel").Member.HomeDir
	trellis := moveCrewHome(t, w, "Trellis").Member.HomeDir

	_, err := repointCrewHome(cli, "Keel", trellis)
	crewErrorContains(t, err, "Trellis's home", trellis)
	_, err = repointCrewHome(cli, "Keel", crewHome(w, "alder"))
	crewErrorContains(t, err, "attn's data folder", dataHome)

	if err := os.Rename(notebook, dataHome); err != nil {
		t.Fatal(err)
	}
	if got, err := repointCrewHome(cli, "Keel", dataHome); err != nil || got.HomeDir != dataHome {
		t.Fatalf("repoint into the data folder: %+v %v", got, err)
	}
	w.restart()
	cli = w.Client()
	if got := crewRosterMember(t, cli, "keel"); got.HomeDir != dataHome {
		t.Fatalf("a home back in the data folder after a restart: %+v", got)
	}
	if moved := moveCrewHome(t, w, "Keel"); moved.Member.HomeDir != notebook || moved.PreviousHome != dataHome {
		t.Fatalf("move-home after coming back: %+v", moved)
	}
}

func TestARepointOverlappingAnotherProfilesMemberDoesNotNameIt(t *testing.T) {
	w := newCrewWorld(t)
	app := w.App()
	cli := w.Client().WithGardenProfile(app.SelectedProfile(), "")
	other := createProfile(app, "Other")
	root := w.Path("other-notebook")
	setSetting(t, w.AppOn(other.ID), "notebook.root", root)
	hidden := createCrew(t, w.Client().WithGardenProfile(other.ID, ""), "Hidden")
	if err := os.WriteFile(filepath.Join(root, crew.CharterFileName), []byte("# Not Keel\n"), 0o644); err != nil {
		t.Fatal(err)
	}
	_, err := repointCrewHome(cli, "Keel", root)
	crewErrorContains(t, err, "overlaps another crew member's home")
	if err != nil && (strings.Contains(err.Error(), "Hidden") || strings.Contains(err.Error(), hidden.HomeDir)) {
		t.Fatalf("the refusal names another profile's member: %v", err)
	}
}

func TestWakingAMemberTrustsItsHomeInTheHarnessConfig(t *testing.T) {
	w := newCrewWorld(t, fakeagent.Claude, fakeagent.Codex)
	cli := w.Client()
	config := filepath.Join(os.Getenv(toolhome.EnvVar), ".claude.json")
	original := `{"numStartups":3,"oauthAccount":{"email":"kept"},"projects":{"/elsewhere":{"allowedTools":["Read"]}}}`
	if err := os.WriteFile(config, []byte(original), 0o600); err != nil {
		t.Fatal(err)
	}
	trusted := func(folder string) bool {
		t.Helper()
		raw, err := os.ReadFile(config)
		if err != nil {
			t.Fatal(err)
		}
		var read struct {
			NumStartups  int
			OauthAccount struct{ Email string }
			Projects     map[string]struct {
				AllowedTools           []string
				HasTrustDialogAccepted bool
			}
		}
		if err := json.Unmarshal(raw, &read); err != nil {
			t.Fatal(err)
		}
		if read.NumStartups != 3 || read.OauthAccount.Email != "kept" || len(read.Projects["/elsewhere"].AllowedTools) != 1 {
			t.Fatalf("trusting a folder changed the rest of Claude's config: %s", raw)
		}
		return read.Projects[folder].HasTrustDialogAccepted
	}

	claudeHome, err := filepath.EvalSymlinks(crewRosterMember(t, cli, "keel").HomeDir)
	if err != nil {
		t.Fatal(err)
	}
	w.Launched(string(startCrew(t, cli, "Keel", "claude").SessionID))
	if !trusted(claudeHome) {
		t.Fatalf("Claude's config doesn't trust Keel's home %s", claudeHome)
	}

	codexHome := crewRosterMember(t, cli, "alder").HomeDir
	w.LeaveCodexFolderTrustUnanswered(codexHome)
	w.Launched(string(startCrew(t, cli, "Alder", "codex").SessionID))
	if got := w.CodexFolderTrust(codexHome); got != "trusted" {
		t.Fatalf("Codex saves Alder's home as %q, want trusted", got)
	}

	chosen := w.Path("chosen")
	if err := os.MkdirAll(chosen, 0o755); err != nil {
		t.Fatal(err)
	}
	setCrew(t, cli, "Trellis", protocol.CrewSetMessage{Cwd: protocol.Ptr(chosen)})
	w.Launched(string(startCrew(t, cli, "Trellis", "claude").SessionID))
	if resolved, _ := filepath.EvalSymlinks(chosen); trusted(resolved) {
		t.Fatalf("a folder the user chose was trusted without asking: %s", resolved)
	}
}

func TestWakingAMemberTrustsItsHomeInTheConfigTheLoginShellNames(t *testing.T) {
	w := &world{World: prepareWorld(t, fakeagent.Claude, fakeagent.Codex)}
	writeCrewHomes(t, w)
	claudeConfig, codexHome := w.Path("login-claude"), w.Path("login-codex")
	for _, dir := range []string{claudeConfig, codexHome} {
		if err := os.MkdirAll(dir, 0o700); err != nil {
			t.Fatal(err)
		}
	}
	if err := os.WriteFile(filepath.Join(claudeConfig, ".claude.json"), []byte("{}"), 0o600); err != nil {
		t.Fatal(err)
	}
	profile := w.Path("profile")
	if err := os.WriteFile(profile, []byte(fmt.Sprintf("export CLAUDE_CONFIG_DIR='%s'\nexport CODEX_HOME='%s'\n", claudeConfig, codexHome)), 0o600); err != nil {
		t.Fatal(err)
	}
	shell := w.Path("login-shell")
	if err := fakeagent.WriteExecutable(shell, []byte("#!/bin/sh\n. '"+profile+"'\nexec /bin/sh \"$@\"\n"), 0o755); err != nil {
		t.Fatal(err)
	}
	t.Setenv("SHELL", shell)
	w.start()
	cli := w.Client()

	claudeHome, err := filepath.EvalSymlinks(crewRosterMember(t, cli, "keel").HomeDir)
	if err != nil {
		t.Fatal(err)
	}
	w.Launched(string(startCrew(t, cli, "Keel", "claude").SessionID))
	raw, err := os.ReadFile(filepath.Join(claudeConfig, ".claude.json"))
	if err != nil {
		t.Fatalf("Claude's config in the folder the login shell names: %v", err)
	}
	var claude struct {
		Projects map[string]struct{ HasTrustDialogAccepted bool }
	}
	if err := json.Unmarshal(raw, &claude); err != nil || !claude.Projects[claudeHome].HasTrustDialogAccepted {
		t.Fatalf("Claude's config in %s doesn't trust Keel's home %s: %s %v", claudeConfig, claudeHome, raw, err)
	}

	alder := crewRosterMember(t, cli, "alder").HomeDir
	w.LeaveCodexFolderTrustUnanswered(alder)
	resolvedAlder, err := filepath.EvalSymlinks(alder)
	if err != nil {
		t.Fatal(err)
	}
	w.Launched(string(startCrew(t, cli, "Alder", "codex").SessionID))
	codexConfig, err := os.ReadFile(filepath.Join(codexHome, "config.toml"))
	if err != nil || !strings.Contains(string(codexConfig), resolvedAlder) || !strings.Contains(string(codexConfig), `trust_level = "trusted"`) {
		t.Fatalf("Codex's config in %s doesn't trust Alder's home %s: %s %v", codexHome, alder, codexConfig, err)
	}
}

func TestACodexMemberInAFolderTheUserChoseStillGetsCodexsQuestion(t *testing.T) {
	w := newCrewWorld(t, fakeagent.Codex)
	cli, app := w.Client(), w.App()
	chosen := w.Path("chosen")
	if err := os.MkdirAll(chosen, 0o755); err != nil {
		t.Fatal(err)
	}
	resolved, err := filepath.EvalSymlinks(chosen)
	if err != nil {
		t.Fatal(err)
	}
	setCrew(t, cli, "keel", protocol.CrewSetMessage{Agent: protocol.Ptr("codex"), Cwd: protocol.Ptr(chosen)})
	session := string(startCrew(t, cli, "keel", "").SessionID)
	app.AwaitScreen(session, "Trust this folder?")
	if got := w.CodexFolderTrust(resolved); got != "" {
		t.Fatalf("Codex saves the folder the user chose as %q before the user answered", got)
	}
	app.TypeLine(session, "y")
	w.Launched(session).Prompted()
}
