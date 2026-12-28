package daemon_test

import (
	"path/filepath"
	"testing"

	"github.com/google/uuid"

	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/protocol/homegateway"
)

func shownByNote(path string) homegateway.HomeGatewayFileShownBy {
	return homegateway.HomeGatewayFileShownBy{Notebook: &path}
}

func (p *testPhone) listsNotebook(folder string) homegateway.HomeGatewayNotebookResult {
	p.t.Helper()
	request := uuid.NewString()
	p.send(homegateway.HomeGatewayNotebookFolder{Cmd: "notebook_folder", RequestID: request, Folder: folder})
	var result homegateway.HomeGatewayNotebookResult
	p.answered(request, []string{"notebook_result"}, &result)
	return result
}

func (p *testPhone) findsNotes(words string) homegateway.HomeGatewayNotebookResult {
	p.t.Helper()
	request := uuid.NewString()
	p.send(homegateway.HomeGatewayNotebookNotes{Cmd: "notebook_notes", RequestID: request, Words: words})
	var result homegateway.HomeGatewayNotebookResult
	p.answered(request, []string{"notebook_result"}, &result)
	return result
}

func requireNotebookHolds(t *testing.T, what string, result homegateway.HomeGatewayNotebookResult, paths ...string) {
	t.Helper()
	if result.Error != nil {
		t.Fatalf("%s: %s", what, *result.Error)
	}
	listed := map[string]bool{}
	for _, entry := range result.Entries {
		listed[entry.Path] = true
	}
	for _, path := range paths {
		if !listed[path] {
			t.Errorf("%s holds no %s: %+v", what, path, result.Entries)
		}
		delete(listed, path)
	}
	if len(listed) > 0 {
		t.Errorf("%s also holds %v", what, listed)
	}
}

func TestAPhoneReadsTheNotebookOfItsProfileAndNothingHiddenOutsideOrOfAnotherProfile(t *testing.T) {
	at := newTwoNotebooks(t)
	mine := filepath.Join(at.beside, "mine")
	home := []byte("# Home\n\nSee [the plan](areas/plan.md).\n")
	fsWriteFile(t, filepath.Join(mine, "home.md"), home)
	fsWriteFile(t, filepath.Join(mine, "areas", "plan.md"), []byte("# The plan\n"))
	fsWriteFile(t, filepath.Join(mine, "areas", "shot.png"), pictureBytes(2000))
	fsWriteFile(t, filepath.Join(mine, "areas", ".hidden.md"), []byte("hidden"))
	fsLink(t, at.notebook, filepath.Join(mine, "theirs"))
	if saved := notebookSetting(at.browsing, "notebook.root", mine); !protocol.Deref(saved.Success) {
		t.Fatalf("setting this profile's Notebook folder: %s", protocol.Deref(saved.Error))
	}
	notebookEffectiveRoot(at.browsing, mine)
	setSetting(t, at.browsing, "phone_access_enabled", "true")
	phone, _ := welcomedPhone(t, at.w, at.browsing.SelectedProfile())

	requireNotebookHolds(t, "the folder areas", phone.listsNotebook("areas"), "areas/plan.md", "areas/shot.png")
	requireNotebookHolds(t, "a search", phone.findsNotes("PLAN"), "areas/plan.md")
	for _, folder := range []string{"theirs", "../kept", at.notebook, "areas/.."} {
		for _, entry := range phone.listsNotebook(folder).Entries {
			if filepath.Base(entry.Path) == "secret.md" {
				t.Errorf("%s lists %s of another profile's Notebook", folder, entry.Path)
			}
		}
	}
	requireNotebookHolds(t, "a search for another profile's note", phone.findsNotes("secret"))

	opened := phone.opensFile(shownByNote(""), "home.md")
	if opened.Kind != homegateway.HomeGatewayFileKindMarkdown || protocol.Deref(opened.NotebookPath) != "home.md" {
		t.Errorf("home.md opened as %+v, want markdown at home.md", opened)
	}
	requireReads(t, phone, opened, home)
	linked := phone.opensFile(shownByNote("home.md"), "areas/plan.md#why")
	if protocol.Deref(linked.NotebookPath) != "areas/plan.md" {
		t.Errorf("the link opened %+v, want areas/plan.md", linked)
	}
	if back := phone.opensFile(shownByNote("areas/plan.md"), "../home.md"); protocol.Deref(back.NotebookPath) != "home.md" {
		t.Errorf("the link back opened %+v, want home.md", back)
	}
	secret := filepath.Join(at.notebook, "secret.md")
	for _, target := range []string{"areas/.hidden.md", "../kept/secret.md", secret, "file://" + secret, "theirs/secret.md", "areas", "missing.md"} {
		phone.refusedFile("a path that is not in the Notebook", shownByNote(""), target)
		phone.refusedFile("a link that leads out of the Notebook", shownByNote("home.md"), target)
	}
	session := "s"
	phone.refusedFile("a note and a session at once", homegateway.HomeGatewayFileShownBy{Notebook: new(string), SessionID: &session}, "home.md")
}
