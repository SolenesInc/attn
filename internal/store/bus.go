package store

import (
	"time"

	"github.com/victorarias/attn/internal/stepclock"
)

type BusEvent struct {
	Seq       int64
	Name      string
	Subject   string
	Payload   string
	Source    string
	CreatedAt time.Time
}

func appendBusEventWith(x execer, e BusEvent, now time.Time) (int64, error) {
	res, err := x.Exec(`
		INSERT INTO bus_events (name, subject, payload, source, created_at)
		VALUES (?, ?, ?, ?, ?)
	`, e.Name, e.Subject, e.Payload, e.Source, formatStoredTime(now))
	if err != nil {
		return 0, err
	}
	return res.LastInsertId()
}

func appendBusEventsWith(x execer, events []BusEvent, now time.Time) ([]int64, error) {
	if len(events) == 0 {
		return nil, nil
	}
	if now.IsZero() {
		now = stepclock.Process().Wall()
	}
	seqs := make([]int64, len(events))
	for i, e := range events {
		at := now
		if !e.CreatedAt.IsZero() {
			at = e.CreatedAt
		}
		seq, err := appendBusEventWith(x, e, at)
		if err != nil {
			return nil, err
		}
		seqs[i] = seq
	}
	return seqs, nil
}

func appendFactsForIDs(x execer, factName string, ids []string, now time.Time) error {
	if factName == "" || len(ids) == 0 {
		return nil
	}
	if now.IsZero() {
		now = stepclock.Process().Wall()
	}
	for _, id := range ids {
		if _, err := appendBusEventWith(x, BusEvent{Name: factName, Subject: id}, now); err != nil {
			return err
		}
	}
	return nil
}
