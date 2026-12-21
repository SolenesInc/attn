package daemon_test

import (
	"encoding/base64"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/google/uuid"
	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

const redPNG = "iVBORw0KGgoAAAANSUhEUgAAAAQAAAADCAYAAAC09K7GAAAAEklEQVR4nGP4z8DwHxkzEBQAAGHtF+mRbBMEAAAAAElFTkSuQmCC"

func TestAScreenReadsAPictureItsModulesProgramWroteAndNothingOutsideItsFilesFolder(t *testing.T) {
	w := newWorld(t)
	app, cli := w.App(), w.Client()
	placeSessions(t, w, app, cli, "s1")
	setSetting(t, app, "modules_enabled", "true")
	newFeedModule(t, w, cli)
	profile := awaitModuleSource(app, 0, "feed", 1).ProfileID
	mark := len(app.Log())
	asPerson[protocol.ModuleProgramsResult](t, cli, "module start", command.ModuleStartArgs{Module: "feed", Program: "adapter"})
	awaitAdapterPID(app, mark)
	files := programFiles(t, cli)
	png, err := base64.StdEncoding.DecodeString(redPNG)
	if err != nil {
		t.Fatal(err)
	}
	write := func(path string, content []byte) {
		t.Helper()
		if err := os.MkdirAll(filepath.Dir(path), 0o755); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(path, content, 0o644); err != nil {
			t.Fatal(err)
		}
	}
	write(filepath.Join(files, "photos", "12-345.png"), png)
	write(filepath.Join(files, "notes.txt"), []byte("not a picture"))
	write(filepath.Join(files, "big.png"), make([]byte, 8<<20))
	outside := filepath.Join(files, "..", "secret.png")
	write(outside, png)
	if err := os.Symlink(outside, filepath.Join(files, "photos", "link.png")); err != nil {
		t.Fatal(err)
	}
	read := func(module, path string) protocol.ModulePictureReadResultEvent {
		t.Helper()
		id := uuid.NewString()
		return testworld.Request(app, protocol.ModulePictureReadMessage{Cmd: protocol.CmdModulePictureRead, ProfileID: profile, Module: module, Path: path, RequestID: &id},
			protocol.EventModulePictureReadResult, func(m protocol.ModulePictureReadResultEvent) bool { return protocol.Deref(m.RequestID) == id })
	}

	if got := read("feed", "photos/12-345.png"); !got.Success || protocol.Deref(got.DataUri) != "data:image/png;base64,"+redPNG {
		t.Fatalf("the picture the program wrote = %+v, want it as a PNG data URI", got)
	}
	for _, refused := range []struct{ what, module, path, says string }{
		{"a path up out of the folder", "feed", "../secret.png", "not a file in feed's files folder"},
		{"a link out of the folder", "feed", "photos/link.png", "not a file in feed's files folder"},
		{"an absolute path", "feed", outside, "not a file in feed's files folder"},
		{"a file that is not a picture", "feed", "notes.txt", "not a picture"},
		{"a file over the size one message carries", "feed", "big.png", "attn loads files up to"},
		{"a missing file", "feed", "photos/gone.png", "not a file in feed's files folder"},
		{"a module the profile does not have", "nope", "photos/12-345.png", "nope"},
	} {
		got := read(refused.module, refused.path)
		if got.Success || got.DataUri != nil || !strings.Contains(protocol.Deref(got.Error), refused.says) {
			t.Errorf("%s (%s %s) = success %v, error %q; want refused saying %q", refused.what, refused.module, refused.path, got.Success, protocol.Deref(got.Error), refused.says)
		}
	}
}

func TestAScreenReadsAPictureBundledInItsModuleFolder(t *testing.T) {
	w := newWorld(t)
	app, cli := w.App(), w.Client()
	placeSessions(t, w, app, cli, "s1")
	setSetting(t, app, "modules_enabled", "true")
	folder := newModuleFolder(t, cli, "poster")
	if err := os.Remove(filepath.Join(folder, "poster.luau")); err != nil {
		t.Fatal(err)
	}
	writeModuleFiles(t, folder, map[string]string{"module.toml": "name = \"poster\"\ntitle = \"Poster\"\n"})
	png, err := base64.StdEncoding.DecodeString(redPNG)
	if err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(folder, "logo.png"), png, 0o644); err != nil {
		t.Fatal(err)
	}
	if applied := runModule[protocol.ModuleApplyResult](t, cli, "module apply", command.ModuleApplyArgs{Module: "poster"}); !applied.Applied {
		t.Fatalf("apply = %+v, want poster applied", applied)
	}
	profile := awaitModuleSource(app, 0, "poster", 1).ProfileID
	id := uuid.NewString()
	got := testworld.Request(app, protocol.ModulePictureReadMessage{Cmd: protocol.CmdModulePictureRead, ProfileID: profile, Module: "poster", Path: "logo.png", RequestID: &id},
		protocol.EventModulePictureReadResult, func(m protocol.ModulePictureReadResultEvent) bool { return protocol.Deref(m.RequestID) == id })
	if !got.Success || protocol.Deref(got.DataUri) != "data:image/png;base64,"+redPNG {
		t.Fatalf("bundled module picture = %+v, want PNG data URI", got)
	}
}
