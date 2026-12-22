package timeline

import (
	"context"
	"encoding/json"
	"slices"

	"github.com/victorarias/attn/internal/chatlog"
)

type Query struct {
	From, To int64
	Limit    int
	Work     string
	Waiting  bool
}

func ReadRows(ctx context.Context, chat *chatlog.Chat, q Query) (Page, error) {
	if q.Waiting {
		return waitingRows(ctx, chat)
	}
	over, hides, err := runAt(ctx, chat, q.To)
	if err != nil {
		return Page{}, err
	}
	if q.From != 0 {
		entries, err := span(ctx, chat, q.From, q.To)
		if err != nil {
			return Page{}, err
		}
		run, err := runBefore(ctx, chat, q.From)
		if err != nil {
			return Page{}, err
		}
		if q.Work != "" {
			hides = hidesNothing
		}
		return Page{Rows: Rows(entries, Options{Work: q.Work, Over: over, run: run, hides: hides})}, nil
	}
	limit := q.Limit
	if limit <= 0 {
		limit = PageRows
	}
	var rows []Row
	var run []chatlog.Entry
	project := func() {
		slices.Reverse(run)
		rows = append(Rows(run, Options{Over: over, hides: hides}), rows...)
		run, over, hides = nil, false, hidesNothing
	}
	next := q.To + 1
	if q.To == 0 {
		next = 0
	}
	for {
		page, err := chat.Page(ctx, next, readPage)
		if err != nil {
			return Page{}, err
		}
		if len(page.Entries) == 0 {
			break
		}
		for _, e := range slices.Backward(page.Entries) {
			if _, end := e.Data.(chatlog.End); end && len(run) > 0 {
				project()
				if len(rows) >= limit {
					return Page{Rows: rows, Before: e.Seq}, nil
				}
			}
			run = append(run, e)
		}
		next = page.Entries[0].Seq
	}
	project()
	return Page{Rows: rows}, nil
}

func span(ctx context.Context, chat *chatlog.Chat, from, to int64) ([]chatlog.Entry, error) {
	var pages [][]chatlog.Entry
	next := to + 1
	if to == 0 {
		next = 0
	}
	for {
		page, err := chat.Page(ctx, next, readPage)
		if err != nil {
			return nil, err
		}
		entries := page.Entries
		start, _ := slices.BinarySearchFunc(entries, from, func(e chatlog.Entry, seq int64) int { return int(e.Seq - seq) })
		pages = append(pages, entries[start:])
		if start > 0 || len(entries) < readPage || entries[0].Seq <= from {
			break
		}
		next = entries[0].Seq
	}
	var out []chatlog.Entry
	for _, page := range slices.Backward(pages) {
		out = append(out, page...)
	}
	return out, nil
}

func runBefore(ctx context.Context, chat *chatlog.Chat, before int64) (runStart, error) {
	open, err := chat.RunBefore(ctx, before)
	if err != nil {
		return runStart{}, err
	}
	var run runStart
	for _, e := range open.Entries {
		run.learn(e)
	}
	run.speech, err = chat.SpeechBefore(ctx, before)
	return run, err
}

// runAt tells whether the run that holds the entry at to has ended, and what of it a person does not see.
func runAt(ctx context.Context, chat *chatlog.Chat, to int64) (over bool, hides hiding, err error) {
	if to != 0 {
		e, ended, err := chat.First(ctx, to, chatlog.KindEnd)
		if err != nil {
			return false, hidesNothing, err
		}
		if end, ok := e.Data.(chatlog.End); ended && ok {
			if end.Outcome == chatlog.NoReply {
				return true, hidesAll, nil
			}
			return true, hidesNothing, nil
		}
	}
	speech, err := chat.Speech(ctx)
	return false, hidden(speech), err
}

func waitingRows(ctx context.Context, chat *chatlog.Chat) (Page, error) {
	held, err := chat.Held(ctx)
	if err != nil {
		return Page{}, err
	}
	var rows []Row
	for _, h := range held {
		if h.Answer.Choice != "" {
			continue
		}
		e, found, err := chat.Entry(ctx, h.Call)
		if err != nil {
			return Page{}, err
		}
		d, ok := e.Data.(chatlog.Call)
		if !found || !ok || d.Approval == nil || d.Approval.State != chatlog.ApprovalWaiting {
			continue
		}
		raw, err := json.Marshal(callRow(e, d, false))
		if err != nil {
			return Page{}, err
		}
		rows = append(rows, Row{ID: e.ID, JSON: raw})
	}
	return Page{Rows: rows}, nil
}
