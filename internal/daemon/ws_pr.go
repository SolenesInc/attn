package daemon

import (
	"github.com/victorarias/attn/internal/bus"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/store"
)

func (d *Daemon) handleApprovePRWS(client *wsClient, msg *protocol.ApprovePRMessage) {
	err := d.approvePR(msg.ID)
	result := protocol.PRActionResultMessage{
		Event:   protocol.EventPRActionResult,
		Action:  "approve",
		ID:      msg.ID,
		Success: err == nil,
	}
	if err != nil {
		result.Error = protocol.Ptr(err.Error())
	}
	d.sendToClient(client, result)
	d.RefreshPRs()
}

func (d *Daemon) approvePR(id string) error {
	d.logf("Processing approve for %s", id)
	ghClient, repo, number, _, err := d.clientForPRID(id)
	if err == nil {
		err = ghClient.ApprovePR(repo, number)
	}
	if err != nil {
		d.logf("Approve failed for %s: %v", id, err)
		return err
	}
	d.logf("Approve succeeded for %s", id)
	d.store.MarkPRApproved(id)
	d.store.SetPRHot(id)
	d.life.Go("fetchPRDetailsImmediate", func() { d.fetchPRDetailsImmediate(id) })
	return nil
}

func (d *Daemon) handleMergePRWS(client *wsClient, msg *protocol.MergePRMessage) {
	err := d.mergePR(msg.ID, msg.Method)
	result := protocol.PRActionResultMessage{
		Event:   protocol.EventPRActionResult,
		Action:  "merge",
		ID:      msg.ID,
		Success: err == nil,
	}
	if err != nil {
		result.Error = protocol.Ptr(err.Error())
	}
	d.sendToClient(client, result)
	d.RefreshPRs()
}

func (d *Daemon) mergePR(id, method string) error {
	ghClient, repo, number, _, err := d.clientForPRID(id)
	if err != nil {
		return err
	}
	return ghClient.MergePR(repo, number, method)
}

func (d *Daemon) registerPullRequestCommands(commands *commandRegistry) {
	onSocketCall(commands, protocol.CmdPullRequestCreated, servedInRecovery, d.handlePullRequestCreated)
	onSocket(commands, protocol.CmdQueryPRs, servedInRecovery, d.handleQueryPRs)
	onSocket(commands, protocol.CmdMutePR, servedInRecovery, d.handleMutePR)
	onSocket(commands, protocol.CmdMuteRepo, servedInRecovery, d.handleMuteRepo)
	onSocket(commands, protocol.CmdCollapseRepo, servedInRecovery, d.handleCollapseRepo)
	onSocket(commands, protocol.CmdQueryRepos, servedInRecovery, d.handleQueryRepos)
	onSocket(commands, protocol.CmdQueryAuthors, servedInRecovery, d.handleQueryAuthors)
	onSocket(commands, protocol.CmdFetchPRDetails, servedInRecovery, d.handleFetchPRDetails)
	onSocket(commands, protocol.CmdInjectTestPR, servedInRecovery, d.handleInjectTestPR)
	onApp(commands, protocol.CmdApprovePR, besideClient, servedInRecovery, d.handleApprovePRWS)
	onApp(commands, protocol.CmdMergePR, besideClient, servedInRecovery, d.handleMergePRWS)
	onApp(commands, protocol.CmdRefreshPRs, besideClient, servedInRecovery, d.handleRefreshPRsWS)
	onApp(commands, protocol.CmdFetchPRDetails, besideClient, servedInRecovery, d.handleFetchPRDetailsWS)
	onApp(commands, protocol.CmdMutePR, holdsClientThenQueues, servedInRecovery, d.handleMutePRWS)
	onApp(commands, protocol.CmdMuteRepo, holdsClientThenQueues, servedInRecovery, d.handleMuteRepoWS)
	onApp(commands, protocol.CmdMuteAuthor, holdsClient, servedInRecovery, d.handleMuteAuthorWS)
	onApp(commands, protocol.CmdPRVisited, holdsClientThenQueues, servedInRecovery, d.handlePRVisitedWS)
}

func (d *Daemon) handleMutePRWS(_ *wsClient, msg *protocol.MutePRMessage) {
	pr := d.store.GetPR(msg.ID)
	wasMuted := pr != nil && pr.Muted

	d.store.ToggleMutePR(msg.ID)

	facts := []bus.Event{{Name: FactPRMuteChanged, Subject: msg.ID}}
	if wasMuted {
		d.store.SetPRHot(msg.ID)
		d.life.Go("fetchPRDetailsImmediate", func() { d.fetchPRDetailsImmediate(msg.ID) })
		facts = append(facts, bus.Event{Name: FactPRHeatChanged, Subject: msg.ID})
	}
	d.publishFacts(facts)
}

func (d *Daemon) handleMuteRepoWS(_ *wsClient, msg *protocol.MuteRepoMessage) {
	repoState := d.store.GetRepoState(msg.Repo)
	wasMuted := repoState != nil && repoState.Muted

	d.store.ToggleMuteRepo(msg.Repo)

	var facts []bus.Event
	if wasMuted {
		for _, pr := range d.store.ListPRsByRepo(msg.Repo) {
			d.store.SetPRHot(pr.ID)
			d.life.Go("fetchPRDetailsImmediate", func() { d.fetchPRDetailsImmediate(pr.ID) })
			facts = append(facts, bus.Event{Name: FactPRHeatChanged, Subject: pr.ID})
		}
	}
	facts = append(facts, bus.Event{Name: FactRepoMuteChanged, Subject: msg.Repo})
	d.publishFacts(facts)
}

func (d *Daemon) handleMuteAuthorWS(_ *wsClient, msg *protocol.MuteAuthorMessage) {
	d.store.ToggleMuteAuthor(msg.Author)
	d.publishFact(FactAuthorMuteChanged, msg.Author, nil)
}

func (d *Daemon) handleRefreshPRsWS(client *wsClient, _ *protocol.RefreshPRsMessage) {
	d.logf("Refreshing PRs on request")
	err := d.doRefreshPRsWithResult()
	result := protocol.RefreshPRsResultMessage{
		Event:   protocol.EventRefreshPRsResult,
		Success: err == nil,
	}
	if err != nil {
		result.Error = protocol.Ptr(err.Error())
		d.logf("Refresh PRs failed: %v", err)
	} else {
		d.logf("Refresh PRs succeeded")
	}
	d.sendToClient(client, result)
}

func (d *Daemon) handleFetchPRDetailsWS(client *wsClient, msg *protocol.FetchPRDetailsMessage) {
	d.logf("Fetching PR details")
	updatedPRs, err := d.fetchPRDetailsForID(msg.ID)
	result := protocol.WebSocketEvent{
		Event:   protocol.EventFetchPRDetailsResult,
		Success: protocol.Ptr(err == nil),
	}
	if err != nil {
		result.Error = protocol.Ptr(err.Error())
		d.logf("Fetch PR details failed: %v", err)
	} else {
		result.Prs = protocol.PRsToValues(updatedPRs)
		d.logf("Fetch PR details succeeded")
	}
	d.sendToClient(client, result)
}

func (d *Daemon) handlePRVisitedWS(_ *wsClient, msg *protocol.PRVisitedMessage) {
	d.logf("Marking PR %s as visited", msg.ID)
	d.store.MarkPRVisited(msg.ID)
	facts := []bus.Event{{Name: FactPRVisited, Subject: msg.ID}}
	if _, repo, _, err := protocol.ParsePRID(msg.ID); err == nil {
		for _, pr := range d.store.ListPRs("") {
			if pr.Repo == repo {
				d.store.SetPRHot(pr.ID)
				d.life.Go("fetchPRDetailsImmediate", func() { d.fetchPRDetailsImmediate(pr.ID) })
				facts = append(facts, bus.Event{Name: FactPRHeatChanged, Subject: pr.ID})
			}
		}
	} else {
		d.store.SetPRHot(msg.ID)
		d.life.Go("fetchPRDetailsImmediate", func() { d.fetchPRDetailsImmediate(msg.ID) })
		facts = append(facts, bus.Event{Name: FactPRHeatChanged, Subject: msg.ID})
	}
	d.publishFacts(facts)
}

func (d *Daemon) publishPRChanges(changes store.PRChanges) {
	facts := make([]bus.Event, 0, len(changes.Appeared)+len(changes.Updated)+len(changes.Disappeared))
	for _, id := range changes.Appeared {
		facts = append(facts, bus.Event{Name: FactPRAppeared, Subject: id})
	}
	for _, id := range changes.Updated {
		facts = append(facts, bus.Event{Name: FactPRUpdated, Subject: id})
	}
	for _, id := range changes.Disappeared {
		facts = append(facts, bus.Event{Name: FactPRDisappeared, Subject: id})
	}
	d.publishFacts(facts)
}

func (d *Daemon) projectPRsUpdated() {
	d.projectSnapshot(snapshotPRs, func() {
		d.wsHub.PublishGlobal(&protocol.WebSocketEvent{
			Event: protocol.EventPRsUpdated,
			Prs:   protocol.PRsToValues(d.store.ListPRs("")),
		})
	})
}

func (d *Daemon) projectRepoStatesUpdated() {
	d.projectSnapshot(snapshotRepos, func() {
		d.wsHub.PublishGlobal(&protocol.WebSocketEvent{
			Event: protocol.EventReposUpdated,
			Repos: protocol.RepoStatesToValues(d.store.ListRepoStates()),
		})
	})
}

func (d *Daemon) projectAuthorStatesUpdated() {
	d.projectSnapshot(snapshotAuthors, func() {
		d.wsHub.PublishGlobal(&protocol.WebSocketEvent{
			Event:   protocol.EventAuthorsUpdated,
			Authors: protocol.AuthorStatesToValues(d.store.ListAuthorStates()),
		})
	})
}
