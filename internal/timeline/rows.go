package timeline

import (
	"context"
	"slices"

	"github.com/victorarias/attn/internal/chatlog"
)

// Query names rows of a chat outside its window: with From, the entries From through To; without it, back from To
// until Limit rows are held, and on to where their run begins. With Work, the rows that work row stands for, in place
// of the rows. A zero To reads to the chat's newest entry, and a zero Limit reads PageRows.
type Query struct {
	From, To int64
	Limit    int
	Work     string
}

// ReadRows answers q from the chat's log. A run that To cuts reads as over when its end lies past To, so its work
// folds as the window showed it.
func ReadRows(ctx context.Context, chat *chatlog.Chat, q Query) (Page, error) {
	over, err := endsAfter(ctx, chat, q.To)
	if err != nil {
		return Page{}, err
	}
	if q.From != 0 {
		entries, err := span(ctx, chat, q.From, q.To)
		if err != nil {
			return Page{}, err
		}
		return Page{Rows: Rows(entries, Options{Work: q.Work, Over: over})}, nil
	}
	limit := q.Limit
	if limit <= 0 {
		limit = PageRows
	}
	var rows []Row
	var run []chatlog.Entry
	cut := true
	project := func() {
		slices.Reverse(run)
		rows = append(Rows(run, Options{Over: cut && over}), rows...)
		run, cut = nil, false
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

func endsAfter(ctx context.Context, chat *chatlog.Chat, to int64) (bool, error) {
	if to == 0 {
		return false, nil
	}
	next := int64(0)
	for {
		page, err := chat.Page(ctx, next, readPage)
		if err != nil {
			return false, err
		}
		for _, e := range slices.Backward(page.Entries) {
			if e.Seq <= to {
				return false, nil
			}
			if _, end := e.Data.(chatlog.End); end {
				return true, nil
			}
		}
		if len(page.Entries) < readPage {
			return false, nil
		}
		next = page.Entries[0].Seq
	}
}
