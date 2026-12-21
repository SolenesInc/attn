package daemon

import (
	"strings"

	"github.com/victorarias/attn/internal/docstore"
	"github.com/victorarias/attn/internal/garden"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/who"
)

func (d *Daemon) settleHarvestConditions() (harvested, cleared int) {
	if d.store == nil {
		return 0, 0
	}
	seeds, err := d.armedSeeds()
	if err != nil {
		d.logf("harvest-on-merge: reading armed seeds: %v", err)
		return 0, 0
	}
	for _, seed := range seeds {
		row, found := d.store.SessionPullRequestByID(seed.HarvestWhen.PullRequest)
		if !found {
			d.reportUntrackedHarvestCondition(seed)
			continue
		}
		switch row.State {
		case sessionPullRequestMerged:
			if settled, _, _, err := d.fulfilHarvestWhen(seed, row, seed.HarvestWhen); err != nil {
				d.logf("harvest-on-merge: harvesting %s on %s: %v", seed.ID, row.PRID, err)
				continue
			} else if garden.Closed(settled.Status) {
				harvested++
			} else {
				cleared++
			}
		case sessionPullRequestClosed:
			note := harvestWhenClosedNote(row)
			if _, _, err := d.clearHarvestWhen(seed.ID, seed.HarvestWhen, note, who.Attn()); err != nil {
				d.logf("harvest-on-merge: clearing %s on %s: %v", seed.ID, row.PRID, err)
				continue
			}
			cleared++
		}
	}
	return harvested, cleared
}

func (d *Daemon) armedSeeds() ([]garden.Seed, error) {
	seeds := []garden.Seed{}
	after := ""
	for {
		read, _, err := d.runDocQuery(armedSeedsQuery(after))
		if err != nil {
			return nil, err
		}
		for _, doc := range read.Documents {
			seed, err := garden.Decode(doc.Body)
			if err != nil {
				d.logf("harvest-on-merge: seed %s has an unreadable body: %v", doc.ID, err)
				continue
			}
			if seed.HarvestWhen == nil || strings.TrimSpace(seed.HarvestWhen.PullRequest) == "" {
				continue
			}
			seeds = append(seeds, seed)
		}
		if len(read.Documents) < gardenSnapshotLimit {
			return seeds, nil
		}
		after = read.Documents[len(read.Documents)-1].ID
	}
}

func armedSeedsQuery(after string) docstore.Query {
	return docstore.Query{
		Namespace:  garden.Namespace,
		Collection: garden.CollectionSeeds,
		Filters:    []docstore.Filter{{Field: garden.HarvestWhenPullRequestField, Op: docstore.OpGt, Value: ""}},
		Sort:       &docstore.Sort{Field: garden.HarvestWhenPullRequestField},
		Limit:      gardenSnapshotLimit,
		After:      after,
	}
}

func (d *Daemon) decorateSeedHarvestCheck(seed *protocol.Seed) {
	if seed.HarvestWhen == nil || d.store == nil {
		return
	}
	rec, ok := d.store.SessionPullRequestByID(seed.HarvestWhen.PullRequest)
	if !ok || strings.TrimSpace(rec.StatusFetchedAt) == "" {
		return
	}
	seed.HarvestWhen.CheckedAt = protocol.Ptr(rec.StatusFetchedAt)
}

func (d *Daemon) reportUntrackedHarvestCondition(seed garden.Seed) {
	d.home.harvestWhenMu.Lock()
	if d.home.harvestWhenUntracked == nil {
		d.home.harvestWhenUntracked = map[string]bool{}
	}
	reported := d.home.harvestWhenUntracked[seed.ID]
	d.home.harvestWhenUntracked[seed.ID] = true
	d.home.harvestWhenMu.Unlock()
	if reported {
		return
	}
	d.logf("harvest-on-merge: %s waits on %s and no session records that pull request; it stays armed",
		seed.ID, seed.HarvestWhen.PullRequest)
}
