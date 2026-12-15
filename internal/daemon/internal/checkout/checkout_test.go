package checkout

import (
	"context"
	"errors"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/protocol"
)

func machineWith(dirs map[string]bool) *Resolver {
	return NewResolver(func(_ context.Context, msg protocol.CheckoutInspectMessage) (protocol.CheckoutInspection, error) {
		isDir, exists := dirs[msg.Host+":"+msg.Cwd]
		return protocol.CheckoutInspection{Cwd: msg.Cwd, Exists: exists, IsDirectory: isDir}, nil
	})
}

func TestAnAdmissionOpensOnlyForTheStartAndMachineItWasAdmittedFor(t *testing.T) {
	resolver := machineWith(map[string]bool{"studio:/work/web": true})
	admission, err := resolver.Admit(context.Background(), "session-a", Target{Machine: "studio", Cwd: "/work/web"})
	if err != nil {
		t.Fatalf("admit: %v", err)
	}
	if dir, err := admission.Directory("session-a", "studio"); err != nil || dir != "/work/web" {
		t.Fatalf("Directory = %q, %v; want /work/web", dir, err)
	}
	for name, use := range map[string]func() (string, error){
		"zero admission":  func() (string, error) { return Admission{}.Directory("session-a", "studio") },
		"another session": func() (string, error) { return admission.Directory("session-b", "studio") },
		"another machine": func() (string, error) { return admission.Directory("session-a", "") },
	} {
		if dir, err := use(); err == nil {
			t.Errorf("%s: Directory = %q with no error; want a refusal", name, dir)
		}
	}
}

func TestAdmitRefusesADirectoryTheMachineDidNotFind(t *testing.T) {
	resolver := machineWith(map[string]bool{"studio:/work/file": false})
	for _, cwd := range []string{"/work/gone", "/work/file"} {
		if _, err := resolver.Admit(context.Background(), "session-a", Target{Machine: "studio", Cwd: cwd}); err == nil {
			t.Errorf("Admit(%s) admitted; want a refusal", cwd)
		}
	}
	if _, err := resolver.Admit(context.Background(), "", Target{Machine: "studio", Cwd: "/work/web"}); err == nil {
		t.Error("Admit for no start admitted; want a refusal")
	}
	failing := NewResolver(func(context.Context, protocol.CheckoutInspectMessage) (protocol.CheckoutInspection, error) {
		return protocol.CheckoutInspection{}, errors.New("bridge down")
	})
	if _, err := failing.Admit(context.Background(), "session-a", Target{Machine: "studio", Cwd: "/work/web"}); err == nil || !strings.Contains(err.Error(), "bridge down") {
		t.Errorf("Admit through a failed inspection = %v; want the inspection error", err)
	}
}

func TestReadyHoldsOnlyADirectoryThisMachineVerified(t *testing.T) {
	dir := t.TempDir()
	file := filepath.Join(dir, "file")
	if err := os.WriteFile(file, nil, 0o600); err != nil {
		t.Fatal(err)
	}
	var got string
	if err := WithReady(dir, func(ready Ready) (err error) { got, err = ready.Path(); return err }); err != nil || got != dir {
		t.Fatalf("WithReady(%s) gave %q, %v", dir, got, err)
	}
	for _, cwd := range []string{"", filepath.Join(dir, "gone"), file} {
		called := false
		if err := WithReady(cwd, func(Ready) error { called = true; return nil }); err == nil || called {
			t.Errorf("WithReady(%q) = %v, called %v; want a refusal before use", cwd, err, called)
		}
	}
	if path, err := (Ready{}).Path(); err == nil {
		t.Errorf("zero Ready gave %q; want a refusal", path)
	}
}
