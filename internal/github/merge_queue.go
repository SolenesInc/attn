package github

import (
	"context"
	"encoding/json"
	"fmt"
	"strconv"
	"strings"

	"github.com/victorarias/attn/internal/protocol"
)

type mergeQueueEntry struct {
	State    string `json:"state"`
	Position int    `json:"position"`
}

type mergeQueueAnswer struct {
	Data map[string]*struct {
		PullRequest *struct {
			Entry *mergeQueueEntry `json:"mergeQueueEntry"`
		} `json:"pullRequest"`
	} `json:"data"`
}

func mergeQueueQuery(prs []*protocol.PR) string {
	var query strings.Builder
	query.WriteString("query PullRequestMergeQueue{")
	for i, pr := range prs {
		owner, name, _ := strings.Cut(pr.Repo, "/")
		fmt.Fprintf(&query, "p%d:repository(owner:%s,name:%s){pullRequest(number:%d){mergeQueueEntry{state position}}}",
			i, strconv.Quote(owner), strconv.Quote(name), pr.Number)
	}
	query.WriteString("}")
	return query.String()
}

func (c *Client) setMergeQueueEntries(prs []*protocol.PR) error {
	if len(prs) == 0 {
		return nil
	}
	body, err := c.GraphQL(context.Background(), mergeQueueQuery(prs), nil)
	if err != nil {
		return fmt.Errorf("fetch merge queue entries: %w", err)
	}
	var answer mergeQueueAnswer
	if err := json.Unmarshal(body, &answer); err != nil {
		return fmt.Errorf("parse merge queue entries: %w", err)
	}
	for i, pr := range prs {
		found := answer.Data["p"+strconv.Itoa(i)]
		if found == nil || found.PullRequest == nil || found.PullRequest.Entry == nil {
			continue
		}
		entry := found.PullRequest.Entry
		pr.MergeQueueState = protocol.Ptr(strings.ToUpper(entry.State))
		pr.MergeQueuePosition = protocol.Ptr(entry.Position)
	}
	return nil
}
