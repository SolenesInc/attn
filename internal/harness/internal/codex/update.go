package codex

import (
	"context"
	"errors"
	"fmt"
	"strings"

	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/machinename"
	"github.com/victorarias/attn/internal/protocol"
)

const (
	notificationKindCodexUpdate = "codex_update_available"
	notificationActionInstall   = "install_codex_update"
	notificationSeverityInfo    = "info"
)

func (h codexHarness) targets(machine *string, all bool) ([]machinename.Machine, error) {
	machines, err := h.host.Machines()
	if err != nil {
		return nil, err
	}
	if all {
		if machine != nil {
			return nil, errors.New("choose one machine or all machines")
		}
		return machines, nil
	}
	name := machinename.HomeName
	if machine != nil {
		name = *machine
	}
	target, err := machinename.Read(name, machines)
	if err != nil {
		return nil, err
	}
	return []machinename.Machine{target}, nil
}

func (h codexHarness) handleCodexMachines(ctx context.Context, raw any) protocol.Response {
	msg := raw.(*protocol.CodexMachinesMessage)
	profile, name, err := h.host.Profiles().Resolve(protocol.Deref(msg.CallerSessionID), protocol.Deref(msg.Profile))
	if err != nil {
		return protocol.Response{Error: protocol.Ptr(err.Error())}
	}
	targets, err := h.targets(msg.Machine, protocol.Deref(msg.All))
	if err != nil {
		return protocol.Response{Error: protocol.Ptr(err.Error())}
	}
	reply := protocol.Response{Ok: true}
	for _, target := range targets {
		result := h.onMachine(ctx, target, profile, name, msg.Action)
		reply.CodexMachines = append(reply.CodexMachines, result)
	}
	return reply
}

func (h codexHarness) onMachine(ctx context.Context, target machinename.Machine, profile, name string, action protocol.CodexMachineAction) protocol.CodexMachineResult {
	reply, err := h.host.CallMachine(ctx, protocol.CodexMachineMessage{
		Cmd: protocol.CmdCodexMachine, Host: target.ID, Action: action, ProfileID: profile, ProfileName: name,
	})
	if err != nil {
		reply.Error = protocol.Ptr(err.Error())
	}
	return protocol.CodexMachineResult{Machine: target.Name, Output: reply.Data, Status: reply.CodexStatusResult, Error: reply.Error}
}

func (h codexHarness) handleCodexMachine(ctx context.Context, raw any) protocol.Response {
	msg := raw.(*protocol.CodexMachineMessage)
	binary, err := h.shared.binary("")
	if err != nil {
		return protocol.Response{Error: protocol.Ptr(err.Error())}
	}
	var reply protocol.Response
	switch msg.Action {
	case protocol.CodexMachineActionUpdate:
		var output []byte
		output, err = h.host.RunBinary(ctx, binary, "update")
		reply.Data = protocol.Ptr(string(output))
		h.shared.refreshInstalled()
	case protocol.CodexMachineActionStatus:
		h.shared.refreshInstalled()
	case protocol.CodexMachineActionRestart, protocol.CodexMachineActionRestartNow:
		err = h.shared.requestRestart(msg.ProfileID, msg.Action == protocol.CodexMachineActionRestartNow)
	default:
		err = fmt.Errorf("unknown Codex action %q", msg.Action)
	}
	reply.Ok = err == nil
	if err != nil {
		reply.Error = protocol.Ptr(err.Error())
	}
	reply.CodexStatusResult = &protocol.CodexStatusResult{
		ProfileID: msg.ProfileID, ProfileName: msg.ProfileName, Executable: binary, SharedCodex: h.shared.wireState(msg.ProfileID),
	}
	return reply
}

func (h codexHarness) handleInstallCodexUpdate(profile string, raw any) any {
	msg := raw.(*protocol.InstallCodexUpdateMessage)
	targets, err := h.targets(msg.Machine, protocol.Deref(msg.All))
	for _, target := range targets {
		if failure := h.installUpdate(target, profile, msg.DesktopID); failure != nil {
			err = errors.Join(err, fmt.Errorf("%s: %w", target.Name, failure))
		}
	}
	result := protocol.InstallCodexUpdateResultMessage{Event: protocol.EventInstallCodexUpdateResult, RequestID: msg.RequestID, Success: err == nil, ProfileID: profile, SharedCodex: h.shared.wireState(profile)}
	if err != nil {
		result.Error = protocol.Ptr(err.Error())
	}
	return result
}

func (h codexHarness) installUpdate(target machinename.Machine, profileID, desktopID string) error {
	ctx := h.host.Life().Context()
	status := h.onMachine(ctx, target, profileID, "", protocol.CodexMachineActionStatus)
	if status.Error != nil {
		return errors.New(*status.Error)
	}
	command := codexShellQuote(status.Status.Executable) + " update"
	label := "Codex update"
	if !target.Home {
		label += " on " + target.Name
	}
	ran, err := h.host.RunInShellTile(ctx, target.ID, profileID, desktopID, label, command)
	if ran {
		after := h.onMachine(ctx, target, profileID, "", protocol.CodexMachineActionStatus)
		if after.Error != nil {
			return errors.Join(err, errors.New(*after.Error))
		}
	}
	var noMarks harness.NoShellMarksError
	if errors.As(err, &noMarks) {
		return protocol.Refuse(protocol.RefusalWrongState, "your shell %s gives attn no command marks, so attn can't run Codex's update and tell when it finishes; run {attn codex update --machine %s} instead", noMarks.Shell, target.ID)
	}
	var exited harness.ShellExitError
	if errors.As(err, &exited) {
		return fmt.Errorf("the update exited %d; its output is in the tile", exited.Code)
	}
	return err
}

func codexShellQuote(s string) string {
	if s != "" && strings.Trim(s, "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789-_./+@%") == "" {
		return s
	}
	return "'" + strings.ReplaceAll(s, "'", `'\''`) + "'"
}

func (r *codexShared) offerUpdate() {
	r.mu.Lock()
	installed, latest := r.installed, r.latest
	r.mu.Unlock()
	offered := ""
	if codexOlder(installed, latest) {
		offered = latest
	}
	existing, err := r.host.Notifications().List()
	if err != nil {
		r.host.Logf("shared Codex: list notifications: %v", err)
		return
	}
	for _, n := range existing {
		installedIt := codexReleaseVersion(installed) && !codexOlder(installed, n.SourceID)
		replaced := codexOlder(n.SourceID, offered)
		if n.Kind != notificationKindCodexUpdate || !(installedIt || replaced) {
			continue
		}
		if err := r.host.Notifications().Resolve(n.ID); err != nil {
			r.host.Logf("shared Codex: resolve the Codex %s update notification: %v", n.SourceID, err)
		}
	}
	if offered == "" {
		return
	}
	impact := "Install runs codex update in a terminal tile. Shared Codex moves to it once your agents are idle."
	if err := r.host.Notifications().Ensure(harness.Notification{
		ID:         notificationKindCodexUpdate + ":" + offered,
		Kind:       notificationKindCodexUpdate,
		Severity:   notificationSeverityInfo,
		Title:      "Codex " + offered + " is available",
		Body:       impact,
		Trigger:    "The daily codex doctor check found a newer Codex than the installed " + installed + ".",
		Impact:     impact,
		Actions:    []harness.NotificationAction{{Kind: notificationActionInstall, Label: "Install"}},
		SourceKind: codexID,
		SourceID:   offered,
	}); err != nil {
		r.host.Logf("shared Codex: notify about Codex %s: %v", offered, err)
	}
}

func (h codexHarness) handleCodexStatus(_ context.Context, raw any) protocol.Response {
	msg := raw.(*protocol.CodexStatusMessage)
	profileID, profileName, err := h.host.Profiles().Resolve(protocol.Deref(msg.CallerSessionID), protocol.Deref(msg.Profile))
	if err != nil {
		return protocol.Response{Ok: false, Error: protocol.Ptr(err.Error())}
	}
	if protocol.Deref(msg.Refresh) {
		h.shared.refreshInstalled()
	}
	binary, _ := h.shared.binary("")
	return protocol.Response{Ok: true, CodexStatusResult: &protocol.CodexStatusResult{
		ProfileID:   profileID,
		ProfileName: profileName,
		Executable:  binary,
		SharedCodex: h.shared.wireState(profileID),
	}}
}

func (h codexHarness) handleRestartSharedCodexCLI(_ context.Context, raw any) protocol.Response {
	msg := raw.(*protocol.RestartSharedCodexMessage)
	if err := h.shared.requestRestart(msg.ProfileID, msg.Now); err != nil {
		return protocol.Response{Ok: false, Error: protocol.Ptr(err.Error())}
	}
	return protocol.Response{Ok: true}
}
