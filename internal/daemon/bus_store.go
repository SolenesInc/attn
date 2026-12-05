package daemon

import (
	"encoding/json"
	"time"

	"github.com/victorarias/attn/internal/bus"
	"github.com/victorarias/attn/internal/store"
)

var _ bus.Store = (*sqlBusStore)(nil)

type sqlBusStore struct{ store *store.Store }

func (d *Daemon) newSQLBusStore() *sqlBusStore { return &sqlBusStore{store: d.store} }

func NewBusStore(s *store.Store) bus.Store { return &sqlBusStore{store: s} }

func (a *sqlBusStore) Append(e bus.Event, now time.Time) (int64, error) {
	return a.store.AppendBusEvent(store.BusEvent{
		Name:    e.Name,
		Subject: e.Subject,
		Payload: string(e.Payload),
		Source:  e.Source,
	}, now)
}

func (a *sqlBusStore) AppendBatch(events []bus.Event, now time.Time) ([]int64, error) {
	rows := make([]store.BusEvent, len(events))
	for i, e := range events {
		rows[i] = store.BusEvent{
			Name:    e.Name,
			Subject: e.Subject,
			Payload: string(e.Payload),
			Source:  e.Source,
		}
	}
	return a.store.AppendBusEvents(rows, now)
}

func (a *sqlBusStore) Since(cursor int64, limit int) ([]bus.Event, error) {
	rows, err := a.store.BusEventsSince(cursor, limit)
	if err != nil {
		return nil, err
	}
	out := make([]bus.Event, 0, len(rows))
	for _, r := range rows {
		out = append(out, bus.Event{
			Seq:       r.Seq,
			Name:      r.Name,
			Subject:   r.Subject,
			Payload:   json.RawMessage(r.Payload),
			Source:    r.Source,
			CreatedAt: r.CreatedAt,
		})
	}
	return out, nil
}

func (a *sqlBusStore) Bounds() (int64, int64, error) { return a.store.BusBounds() }

func (a *sqlBusStore) GetConsumer(name string) (bus.Consumer, bool, error) {
	rec, ok, err := a.store.GetBusConsumer(name)
	if err != nil || !ok {
		return bus.Consumer{}, ok, err
	}
	return busConsumerFromRow(rec), true, nil
}

func (a *sqlBusStore) SaveConsumer(c bus.Consumer, now time.Time) error {
	return a.store.SaveBusConsumer(store.BusConsumer{
		Name:    c.Name,
		Cursor:  c.Cursor,
		Filter:  c.Filter,
		Enabled: c.Enabled,
	}, now)
}

func (a *sqlBusStore) DeleteConsumer(name string) error {
	return a.store.DeleteBusConsumer(name)
}

func (a *sqlBusStore) SetCursor(name string, cursor int64, now time.Time) (bool, error) {
	return a.store.SetBusConsumerCursor(name, cursor, now)
}

func (a *sqlBusStore) ListConsumers() ([]bus.Consumer, error) {
	rows, err := a.store.ListBusConsumers()
	if err != nil {
		return nil, err
	}
	out := make([]bus.Consumer, 0, len(rows))
	for _, r := range rows {
		out = append(out, busConsumerFromRow(r))
	}
	return out, nil
}

func (a *sqlBusStore) Trim(cutoff time.Time) (int, error) { return a.store.TrimBusEvents(cutoff) }

func (a *sqlBusStore) Compact(names []string, floor int64) (int, error) {
	return a.store.CompactBusEvents(names, floor)
}

func (a *sqlBusStore) Producers(cutoffs []time.Time) ([]bus.ProducerRow, error) {
	rows, err := a.store.BusProducers(cutoffs)
	if err != nil {
		return nil, err
	}
	out := make([]bus.ProducerRow, 0, len(rows))
	for _, r := range rows {
		out = append(out, bus.ProducerRow{
			Name:     r.Name,
			Events:   r.Events,
			Bytes:    r.Bytes,
			Subjects: r.Subjects,
			Recent:   r.Recent,
		})
	}
	return out, nil
}

func (a *sqlBusStore) EventTimeAt(seq int64) (time.Time, bool, error) {
	return a.store.BusEventTimeAt(seq)
}

func (a *sqlBusStore) PendingBytes(above int64) (int64, error) {
	return a.store.BusPendingBytes(above)
}

func busConsumerFromRow(r store.BusConsumer) bus.Consumer {
	return bus.Consumer{
		Name:          r.Name,
		Cursor:        r.Cursor,
		Filter:        r.Filter,
		Enabled:       r.Enabled,
		PinsRetention: r.PinsRetention,
		UpdatedAt:     r.UpdatedAt,
	}
}
