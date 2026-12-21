package daemon

import "github.com/victorarias/attn/internal/protocol"

type currentStateProjection struct {
	Sessions    []protocol.Session
	Prs         []protocol.PR
	Repos       []protocol.RepoState
	Authors     []protocol.AuthorState
	GithubHosts []string
	Crew        []protocol.CrewMember
}

func (d *Daemon) currentStateProjection(profileID string, machineWide bool) currentStateProjection {
	return currentStateProjection{
		Sessions:    d.sessionsForProfile(profileID, machineWide),
		Prs:         protocol.PRsToValues(d.store.ListPRs("")),
		Repos:       protocol.RepoStatesToValues(d.store.ListRepoStates()),
		Authors:     protocol.AuthorStatesToValues(d.store.ListAuthorStates()),
		GithubHosts: d.gitHubHosts(),
		Crew:        d.crewForProfile(profileID),
	}
}

func (d *Daemon) sessionsForProfile(profileID string, machineWide bool) []protocol.Session {
	if d.store == nil {
		return []protocol.Session{}
	}
	return d.filterSessionsForProfile(d.sessionsForBroadcast(d.store.List("")), profileID, machineWide)
}

func (d *Daemon) filterSessionsForProfile(all []protocol.Session, profileID string, machineWide bool) []protocol.Session {
	if machineWide {
		if all == nil {
			return []protocol.Session{}
		}
		return all
	}
	if profileID == "" {
		return []protocol.Session{}
	}
	filtered := make([]protocol.Session, 0, len(all))
	for _, s := range all {
		if s.ProfileID == profileID || d.isMoveCheckSession(s.ID) {
			filtered = append(filtered, s)
		}
	}
	return filtered
}
