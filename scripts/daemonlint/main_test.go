package main

import (
	"os"
	"path/filepath"
	"strings"
	"testing"
)

func TestDaemonLintEnforcesGlobalBroadcastAllowanceAndProjectionScope(t *testing.T) {
	dir := t.TempDir()
	src := `package daemon

type wsClient struct{}
type hub struct{}
func (*hub) PublishGlobal(any) {}
func (*hub) PublishToProfile(string, any) {}
func (*hub) PublishToMatching(func(*wsClient) bool, any) {}
func (*hub) PublishPerProfile(func(string) (any, bool)) {}
func (*hub) ForEachClient(func(*wsClient)) {}

type Daemon struct{ wsHub *hub }
func (*Daemon) sendToClient(*wsClient, any) bool { return true }
func (*Daemon) sendOutbound(*wsClient, any) bool { return true }
func (*Daemon) pushOne(*wsClient) {}

func (d *Daemon) projectUnapprovedGlobal() {
	d.wsHub.PublishGlobal("leak")
}

func (d *Daemon) projectUnapprovedMatching() {
	d.wsHub.PublishToMatching(func(*wsClient) bool { return true }, "leak")
}

func (d *Daemon) projectUnapprovedClientLoopSend() {
	d.wsHub.ForEachClient(func(c *wsClient) {
		d.sendToClient(c, "leak")
	})
}

func (d *Daemon) projectUnapprovedClientLoopCallback() {
	d.wsHub.ForEachClient(d.pushOne)
}

func (d *Daemon) collectAndSendLater() {
	var clients []*wsClient
	d.wsHub.ForEachClient(func(c *wsClient) {
		clients = append(clients, c)
	})
	for _, c := range clients {
		d.sendOutbound(c, "leak")
	}
}

func (d *Daemon) readOnlyForEachClient() int {
	n := 0
	d.wsHub.ForEachClient(func(*wsClient) { n++ })
	return n
}

func (d *Daemon) handleOutsideProjection() {
	d.wsHub.PublishToProfile("p1", "ok-if-in-project")
}

func (d *Daemon) projectProfileScoped() {
	d.wsHub.PublishToProfile("p1", "scoped")
	d.wsHub.PublishPerProfile(func(string) (any, bool) { return "scoped", true })
}
`
	if err := os.WriteFile(filepath.Join(dir, "sample.go"), []byte(src), 0o600); err != nil {
		t.Fatal(err)
	}
	violations, err := daemonViolations(dir)
	if err != nil {
		t.Fatal(err)
	}
	want := map[string]string{
		"(*Daemon).projectUnapprovedGlobal":             "uses wsHub.PublishGlobal without an explicit home/machine-global allowance",
		"(*Daemon).projectUnapprovedMatching":           "uses wsHub.PublishToMatching without an explicit profile-isolation allowance",
		"(*Daemon).projectUnapprovedClientLoopSend":     "sends wire messages inside or from a wsHub.ForEachClient loop without an explicit profile-isolation allowance",
		"(*Daemon).projectUnapprovedClientLoopCallback": "sends wire messages inside or from a wsHub.ForEachClient loop without an explicit profile-isolation allowance",
		"(*Daemon).collectAndSendLater":                 "sends wire messages inside or from a wsHub.ForEachClient loop without an explicit profile-isolation allowance",
		"(*Daemon).handleOutsideProjection":             "broadcasts wire traffic outside a project* function",
	}
	for fn, rule := range want {
		found := false
		for _, v := range violations {
			if strings.Contains(v, " in "+fn+": ") && strings.Contains(v, rule) {
				found = true
			}
		}
		if !found {
			t.Errorf("%s: missing violation %q; got:\n%s", fn, rule, strings.Join(violations, "\n"))
		}
	}
	if len(violations) != len(want) {
		t.Errorf("got %d violations, want %d:\n%s", len(violations), len(want), strings.Join(violations, "\n"))
	}
}

func TestDaemonLintRefusesACommandWhoseRegistrationIsIncomplete(t *testing.T) {
	dir := t.TempDir()
	src := `package daemon

func (d *Daemon) registerCommands() {
	d.registerDesktopCommands(nil)
}

func (d *Daemon) registerDesktopCommands(commands *commandRegistry) {
	onApp(commands, protocol.CmdDesktopRename, holdsClient, servedInRecovery, d.handleDesktopRename)
	onApp(commands, protocol.CmdDesktopClose, holdsClient, someRule, d.handleDesktopClose)
	onApp(commands, protocol.CmdDesktopCreate, holdsClient, refusedInRecovery, d.handleDesktopCreate)
	onApp(commands, protocol.CmdDesktopCreate, holdsClient, refusedInRecovery, d.handleDesktopCreate)
	onApp(commands, name, holdsClient, servedInRecovery, d.handleDesktopReorder)
}

func (d *Daemon) registerForgottenCommands(commands *commandRegistry) {
	onApp(commands, protocol.CmdProfileCreate, holdsClient, servedInRecovery, d.handleProfileCreate)
}
`
	if err := os.WriteFile(filepath.Join(dir, "sample.go"), []byte(src), 0o600); err != nil {
		t.Fatal(err)
	}
	_, violations, err := registeredCommands(dir)
	if err != nil {
		t.Fatal(err)
	}
	want := []string{
		"the registration of WS command protocol.CmdDesktopClose does not say what recovery does",
		"WS command protocol.CmdDesktopCreate is registered twice",
		"a registration must name its command as a protocol.Cmd constant",
		"registerForgottenCommands is not called from registerCommands, so WS command protocol.CmdProfileCreate is never registered",
	}
	if len(violations) != len(want) {
		t.Fatalf("got %d violations, want %d:\n%s", len(violations), len(want), strings.Join(violations, "\n"))
	}
	for i := range want {
		if !strings.Contains(violations[i], want[i]) {
			t.Errorf("violation %d = %q, want %q", i, violations[i], want[i])
		}
	}
}

func TestDaemonLintEnforcesProfileStoreBoundaryInHandlers(t *testing.T) {
	dir := t.TempDir()
	src := `package daemon

import "net"

type wsClient struct{}
type profileStore struct{}
func (profileStore) GetSession(string) any { return nil }
func (profileStore) ListSessions(string) any { return nil }

type rawStore struct{}
func (*rawStore) Get(string) any { return nil }
func (*rawStore) List(string) any { return nil }
func (*rawStore) GetDesktop(string) any { return nil }

type Daemon struct{ store *rawStore }
func (d *Daemon) clientStore(*wsClient) profileStore { return profileStore{} }

func (d *Daemon) handleWSRawGet(c *wsClient) {
	_ = d.store.Get("s1")
	_ = d.store.GetDesktop("d1")
}

func (d *Daemon) handleSocketRawList(conn net.Conn) {
	_ = d.store.List("")
}

type commandRegistry struct{}

func (d *Daemon) registerRawCommands(commands *commandRegistry) {
	_ = func() { _ = d.store.Get("s1") }
}

func (d *Daemon) handleWSScoped(c *wsClient) {
	_ = d.clientStore(c).GetSession("s1")
	_ = d.clientStore(c).ListSessions("")
}
`
	if err := os.WriteFile(filepath.Join(dir, "handlers.go"), []byte(src), 0o600); err != nil {
		t.Fatal(err)
	}
	violations, err := daemonViolations(dir)
	if err != nil {
		t.Fatal(err)
	}
	wantSubstrings := []string{
		"in (*Daemon).handleWSRawGet: calls raw d.store.Get in a WS/socket handler",
		"in (*Daemon).handleWSRawGet: calls raw d.store.GetDesktop in a WS/socket handler",
		"in (*Daemon).handleSocketRawList: calls raw d.store.List in a WS/socket handler",
		"in (*Daemon).registerRawCommands: calls raw d.store.Get in a WS/socket handler",
	}
	for _, want := range wantSubstrings {
		found := false
		for _, v := range violations {
			if strings.Contains(v, want) {
				found = true
				break
			}
		}
		if !found {
			t.Errorf("missing violation %q; got:\n%s", want, strings.Join(violations, "\n"))
		}
	}
	if len(violations) != len(wantSubstrings) {
		t.Errorf("got %d violations, want %d:\n%s", len(violations), len(wantSubstrings), strings.Join(violations, "\n"))
	}
}

func TestDaemonLintCatchesHelperDelegatedHandlersAndAutoDerivedProfileStoreMethods(t *testing.T) {
	dir := t.TempDir()
	src := `package daemon

type wsClient struct{}
type homeGatewayConn struct{}
type rawStore struct{}
func (*rawStore) RemovePhonePairing(string, string) {}
func (*rawStore) ActivePhonePairings() {}
func (*rawStore) SetVentDismissed(string, bool) {}
func (*rawStore) SetProfileSetting(string, string, string) {}
func (*rawStore) SaveAttachment(any) {}

type Daemon struct{ store *rawStore }

func (d *Daemon) handleWSRevoke(c *wsClient) {
	d.revokeHelper()
}

func (d *Daemon) homeGatewayRevoke(conn *homeGatewayConn) {
	d.revokeHelper()
}

func (d *Daemon) revokeHelper() {
	d.store.RemovePhonePairing("phone-1", "prof-1")
	d.store.ActivePhonePairings()
}

func (d *Daemon) handleWSVent(c *wsClient) {
	d.ventOuter()
}

func (d *Daemon) ventOuter() {
	d.ventInner()
}

func (d *Daemon) ventInner() {
	d.store.SetVentDismissed("v-1", true)
}

func (d *Daemon) applySetting() {
	d.applyProfileSetting()
}

func (d *Daemon) applyProfileSetting() {
	d.store.SetProfileSetting("prof-1", "notebook_root", "/tmp")
}

func (d *Daemon) attachmentPut() {
	d.saveUploadedAttachment()
}

func (d *Daemon) saveUploadedAttachment() {
	d.store.SaveAttachment(nil)
}

func (d *Daemon) backgroundReconciler() {
	d.store.SetVentDismissed("v-bg", true)
}
`
	if err := os.WriteFile(filepath.Join(dir, "delegated.go"), []byte(src), 0o600); err != nil {
		t.Fatal(err)
	}
	violations, err := daemonViolations(dir)
	if err != nil {
		t.Fatal(err)
	}
	wantSubstrings := []string{
		"in (*Daemon).revokeHelper: calls raw d.store.RemovePhonePairing in a WS/socket handler",
		"in (*Daemon).revokeHelper: calls raw d.store.ActivePhonePairings in a WS/socket handler",
		"in (*Daemon).ventInner: calls raw d.store.SetVentDismissed in a WS/socket handler",
		"in (*Daemon).applyProfileSetting: calls raw d.store.SetProfileSetting in a WS/socket handler",
		"in (*Daemon).saveUploadedAttachment: calls raw d.store.SaveAttachment in a WS/socket handler",
	}
	for _, want := range wantSubstrings {
		found := false
		for _, v := range violations {
			if strings.Contains(v, want) {
				found = true
				break
			}
		}
		if !found {
			t.Errorf("missing violation %q; got:\n%s", want, strings.Join(violations, "\n"))
		}
	}
	if len(violations) != len(wantSubstrings) {
		t.Errorf("got %d violations, want %d:\n%s", len(violations), len(wantSubstrings), strings.Join(violations, "\n"))
	}
}
