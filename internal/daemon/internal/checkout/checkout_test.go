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
	inspect := func(_ context.Context, msg protocol.CheckoutInspectMessage) (protocol.CheckoutInspection, error) {
		isDir, exists := dirs[msg.Host+":"+msg.Cwd]
		return protocol.CheckoutInspection{Cwd: msg.Cwd, Exists: exists, IsDirectory: isDir}, nil
	}
	return NewResolver(inspect, inspect)
}

func refusing(t *testing.T) Inspector {
	return func(_ context.Context, msg protocol.CheckoutInspectMessage) (protocol.CheckoutInspection, error) {
		t.Errorf("inspected %s:%s; this admission must not inspect it", msg.Host, msg.Cwd)
		return protocol.CheckoutInspection{}, errors.New("not this inspection")
	}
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
	down := func(context.Context, protocol.CheckoutInspectMessage) (protocol.CheckoutInspection, error) {
		return protocol.CheckoutInspection{}, errors.New("bridge down")
	}
	failing := NewResolver(down, down)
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

func TestAdmitPresentAsksTheMachineOnlyWhetherTheDirectoryIsThere(t *testing.T) {
	present := machineWith(map[string]bool{"studio:/work/web": true, "studio:/work/file": false})
	resolver := NewResolver(refusing(t), present.present)
	admission, err := resolver.AdmitPresent(context.Background(), "session-a", "studio", "/work/web")
	if err != nil {
		t.Fatalf("AdmitPresent: %v", err)
	}
	if dir, err := admission.Directory("session-a", "studio"); err != nil || dir != "/work/web" {
		t.Fatalf("Directory = %q, %v; want /work/web", dir, err)
	}
	for _, cwd := range []string{"/work/gone", "/work/file"} {
		if _, err := resolver.AdmitPresent(context.Background(), "session-a", "studio", cwd); err == nil {
			t.Errorf("AdmitPresent(%s) admitted; want a refusal", cwd)
		}
	}
}

func TestARecordedAdmissionInspectsNothingAndOpensOnlyForItsStartAndMachine(t *testing.T) {
	admission, err := AdmitRecorded("session-a", "studio", "/work/gone")
	if err != nil {
		t.Fatalf("AdmitRecorded: %v", err)
	}
	if dir, err := admission.Directory("session-a", "studio"); err != nil || dir != "/work/gone" {
		t.Fatalf("Directory = %q, %v; want /work/gone", dir, err)
	}
	if _, err := admission.Directory("session-b", "studio"); err == nil {
		t.Error("another session opened a recorded admission")
	}
	if _, err := admission.Directory("session-a", ""); err == nil {
		t.Error("another machine opened a recorded admission")
	}
	if _, err := AdmitRecorded("", "studio", "/work/gone"); err == nil {
		t.Error("AdmitRecorded for no start admitted; want a refusal")
	}
}

func TestAChatDirectoryPassesItsPathThroughUnchecked(t *testing.T) {
	gone := filepath.Join(t.TempDir(), "gone")
	for _, cwd := range []string{gone, ""} {
		if got, err := ChatDirectory(cwd).Path(); err != nil || got != cwd {
			t.Errorf("ChatDirectory(%q).Path() = %q, %v; want the path unchanged", cwd, got, err)
		}
	}
}
