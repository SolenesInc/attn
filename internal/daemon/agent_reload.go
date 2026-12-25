package daemon

import (
	"context"
	"errors"
	"fmt"
	"slices"
	"strings"

	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/protocol"
)

func (d *Daemon) runAgentReload(ctx context.Context, c command.Caller, a command.AgentReloadArgs) (any, error) {
	if a.All == (len(a.Targets) > 0) {
		return nil, command.Usage("name one or more sessions or crew members, or use {all}")
	}
	if slices.ContainsFunc(a.Targets, func(target string) bool { return strings.TrimSpace(target) == "" }) {
		return nil, command.Usage("target cannot be empty")
	}
	if c.Session == "" {
		return nil, command.Refuse(command.CodeNoSender, "no caller; run inside a session or pass --source-session <id>")
	}
	callerProfile := c.Profile
	if callerProfile == "" {
		callerProfile, _ = d.store.SessionProfileID(c.Session)
	}
	ps := d.profileStore(callerProfile)
	caller := ps.GetSession(c.Session)
	if caller == nil {
		return nil, senderRefusal(string(c.Session), "caller")
	}
	targets := slices.Clone(a.Targets)
	if a.All {
		if d.chiefOfProfile(caller.ProfileID) != caller.ID {
			return nil, command.Refuse("not_chief", "only the profile's chief may reload {all}")
		}
		for _, session := range d.profileStore(caller.ProfileID).ListSessions("") {
			if session.Agent != "shell" {
				targets = append(targets, string(session.ID))
			}
		}
		slices.Sort(targets)
	}

	result := &protocol.AgentReloadResult{Outcomes: []protocol.AgentReloadOutcome{}}
	sessions := []*protocol.Session{}
	seen := map[protocol.SessionID]bool{}
	for _, ref := range targets {
		target, err := d.resolveAgentReloadTarget(ref, caller.ProfileID)
		if err == nil && target.Agent == "shell" {
			err = fmt.Errorf("%s is a shell, not an agent", ref)
		}
		if err != nil {
			result.Outcomes = append(result.Outcomes, protocol.AgentReloadOutcome{Target: ref, Error: protocol.Ptr(err.Error())})
			continue
		}
		if !seen[target.ID] {
			seen[target.ID] = true
			sessions = append(sessions, target)
		}
	}
	if i := slices.IndexFunc(sessions, func(s *protocol.Session) bool { return s.ID == caller.ID }); i >= 0 {
		self := sessions[i]
		sessions = append(slices.Delete(sessions, i, i+1), self)
	}
	for _, target := range sessions {
		err := d.mayActOnSession(command.Caller{Session: caller.ID, Profile: caller.ProfileID}, target, "reload")
		if err == nil {
			err = d.reloadSession(target.ID, 80, 24)
		}
		outcome := protocol.AgentReloadOutcome{Target: string(target.ID), SessionID: protocol.Ptr(target.ID), Success: err == nil}
		if err != nil {
			outcome.Error = protocol.Ptr(err.Error())
		}
		result.Outcomes = append(result.Outcomes, outcome)
	}
	return result, nil
}

func (d *Daemon) resolveAgentReloadTarget(ref, profileID string) (*protocol.Session, error) {
	member, found, err := d.crewMemberIn(profileID, ref)
	if err != nil {
		return nil, err
	}
	if found {
		if session := d.profileStore(profileID).GetSession(member.BindingSession); session != nil && d.crewBindingLive(member) {
			return session, nil
		}
		return nil, fmt.Errorf("crew member %s is between sessions; reload does not start sessions for members", member.Name)
	}
	target, err := d.resolveLiveTargetSession(ref, profileID)
	switch {
	case err == nil:
		return target, nil
	case errors.Is(err, errAmbiguousSession):
		return nil, errors.New(ambiguousSessionMessage(ref, err, "%q matches more than one session; give more of the full id"))
	default:
		return nil, fmt.Errorf("no session or crew member in session matches %q in the caller's profile", ref)
	}
}
