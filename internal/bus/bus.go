package bus

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"os"
	"strings"
	"sync"
	"sync/atomic"
	"time"

	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/stepclock"
)

const (
	DefaultRetention    = 30 * 24 * time.Hour
	DefaultTrimInterval = time.Hour
	DefaultBatchSize    = 200
	DefaultPollInterval = 5 * time.Second
	DefaultRetryBase    = time.Second
	DefaultRetryCap     = 2 * time.Minute
)

const (
	DeliverTimer stepclock.Name = "bus-deliver"
	trimTimer    stepclock.Name = "bus-trim"
)

type LogFunc func(format string, args ...interface{})

type Event struct {
	Seq       int64
	Name      string
	Subject   string
	Payload   json.RawMessage
	Source    string
	CreatedAt time.Time
}

func (e Event) Decode(v any) error {
	if len(e.Payload) == 0 {
		return nil
	}
	return json.Unmarshal(e.Payload, v)
}

type Consumer struct {
	Name          string
	Cursor        int64
	Filter        string
	Enabled       bool
	PinsRetention bool
	UpdatedAt     time.Time
}

type Store interface {
	Append(e Event, now time.Time) (int64, error)
	AppendBatch(events []Event, now time.Time) ([]int64, error)
	Since(cursor int64, limit int) ([]Event, error)
	Bounds() (earliest, head int64, err error)
	GetConsumer(name string) (Consumer, bool, error)
	SaveConsumer(c Consumer, now time.Time) error
	DeleteConsumer(name string) error
	SetCursor(name string, cursor int64, now time.Time) (bool, error)
	ListConsumers() ([]Consumer, error)
	Trim(cutoff time.Time) (int, error)
	Compact(names []string, floor int64) (int, error)
	Producers(cutoffs []time.Time) ([]ProducerRow, error)
	EventTimeAt(seq int64) (time.Time, bool, error)
	PendingBytes(above int64) (int64, error)
}

type Handler func(ctx context.Context, ev Event) error

type Gap struct {
	Cursor   int64
	Earliest int64
	Head     int64
	Missed   int64
}

type PreDrain func(ctx context.Context, consumer Consumer, gap *Gap) error

type Options struct {
	Store        Store
	Log          LogFunc
	Now          func() time.Time
	Retention    time.Duration
	TrimInterval time.Duration
	BatchSize    int
	PollInterval time.Duration
	Clock        *stepclock.Clock
	RetryBase    time.Duration
	RetryCap     time.Duration
	PinAlarmAge  time.Duration
	Compactable  []string
}

type HoldToken uint64

type Bus struct {
	store Store
	log   LogFunc
	now   func() time.Time

	retention    time.Duration
	trimInterval time.Duration
	batchSize    int
	pollInterval time.Duration
	clock        *stepclock.Clock
	retryBase    time.Duration
	retryCap     time.Duration
	pinAlarmAge  time.Duration

	compactable []string

	publishMu sync.Mutex
	marked    atomic.Bool
	announced atomic.Int64

	holdMu      sync.Mutex
	holdsClosed bool
	nextHold    uint64
	holds       map[uint64]int64
	minHeld     atomic.Int64

	mu        sync.Mutex
	durables  []*durable
	ephemeral map[int]*ephemeralSub
	nextSubID int
	started   bool
	stopped   bool
	retiring  map[string]struct{}

	ctx    context.Context
	cancel context.CancelFunc
	wg     sync.WaitGroup
}

type durable struct {
	name     string
	handler  Handler
	preDrain PreDrain

	wake chan struct{}

	ctx      context.Context
	cancel   context.CancelFunc
	done     chan struct{}
	launched bool

	mu       sync.Mutex
	filter   Filter
	cursor   int64
	enabled  bool
	stalled  string
	failures int
	retired  bool
	busy     func()
}

type ephemeralSub struct {
	filter Filter
	fn     func(Event)
}

func New(opts Options) *Bus {
	b := &Bus{
		store:        opts.Store,
		log:          opts.Log,
		now:          opts.Now,
		retention:    nonZeroDuration(opts.Retention, DefaultRetention),
		trimInterval: nonZeroDuration(opts.TrimInterval, DefaultTrimInterval),
		batchSize:    nonZeroInt(opts.BatchSize, DefaultBatchSize),
		pollInterval: nonZeroDuration(opts.PollInterval, DefaultPollInterval),
		clock:        opts.Clock,
		retryBase:    nonZeroDuration(opts.RetryBase, DefaultRetryBase),
		retryCap:     nonZeroDuration(opts.RetryCap, DefaultRetryCap),
		pinAlarmAge:  pinAlarmAgeOrDefault(opts.PinAlarmAge),
		compactable:  append([]string(nil), opts.Compactable...),
		ephemeral:    map[int]*ephemeralSub{},
		retiring:     map[string]struct{}{},
	}
	if b.now == nil {
		b.now = b.clock.Wall
	}
	if b.log == nil {
		b.log = func(string, ...interface{}) {}
	}
	b.ctx, b.cancel = context.WithCancel(context.Background())
	if b.store != nil {
		b.markHead()
	}
	return b
}

func (b *Bus) Publish(name, subject string, payload any) (int64, error) {
	return b.publish(Event{Name: name, Subject: subject}, payload)
}

func (b *Bus) PublishFrom(source, name, subject string, payload any) (int64, error) {
	return b.publish(Event{Name: name, Subject: subject, Source: source}, payload)
}

func (b *Bus) PublishBatch(events []Event) ([]int64, error) {
	if len(events) == 0 {
		return nil, nil
	}
	copied := make([]Event, len(events))
	for i, ev := range events {
		if strings.TrimSpace(ev.Name) == "" {
			return nil, errors.New("bus: publish requires an event name")
		}
		copied[i] = ev
	}
	return b.publishEvents(copied)
}

func (b *Bus) publish(ev Event, payload any) (int64, error) {
	if strings.TrimSpace(ev.Name) == "" {
		return 0, errors.New("bus: publish requires an event name")
	}
	if payload != nil {
		raw, err := json.Marshal(payload)
		if err != nil {
			return 0, fmt.Errorf("bus: marshaling payload for %s: %w", ev.Name, err)
		}
		ev.Payload = raw
	}
	seqs, err := b.publishEvents([]Event{ev})
	if err != nil {
		return 0, err
	}
	return seqs[0], nil
}

func (b *Bus) publishEvents(events []Event) ([]int64, error) {
	b.publishMu.Lock()
	defer b.publishMu.Unlock()

	now := b.now()
	for i := range events {
		events[i].CreatedAt = now
	}

	if b.store == nil {
		for _, ev := range events {
			b.fanoutEphemeral(ev)
		}
		return make([]int64, len(events)), nil
	}

	if !b.marked.Load() {
		b.markHead()
	}

	var (
		seqs []int64
		err  error
	)
	if len(events) == 1 {
		var seq int64
		seq, err = b.store.Append(events[0], now)
		if err == nil {
			seqs = []int64{seq}
		}
	} else {
		seqs, err = b.store.AppendBatch(events, now)
	}
	if err != nil {
		for _, ev := range events {
			b.fanoutEphemeral(ev)
		}
		if len(events) == 1 {
			return nil, fmt.Errorf("bus: appending %s: %w", events[0].Name, err)
		}
		return nil, fmt.Errorf("bus: appending %d events: %w", len(events), err)
	}
	for i := range events {
		events[i].Seq = seqs[i]
	}

	names, wakeAll := b.announceLocked(events)
	b.wakeDurablesFor(names, wakeAll)
	return seqs, nil
}

func (b *Bus) Retention() time.Duration {
	return b.retention
}

func (b *Bus) Announce() {
	if b.store == nil {
		return
	}
	pausepoint.At(pausepoint.BusAnnounce)
	b.publishMu.Lock()
	defer b.publishMu.Unlock()
	names, wakeAll := b.announceLocked(nil)
	b.wakeDurablesFor(names, wakeAll)
}

func (b *Bus) Hold(minSeq int64) HoldToken {
	if b == nil || minSeq <= 0 {
		return 0
	}
	b.holdMu.Lock()
	defer b.holdMu.Unlock()
	if b.holdsClosed {
		return 0
	}
	if b.holds == nil {
		b.holds = make(map[uint64]int64)
	}
	b.nextHold++
	token := b.nextHold
	b.holds[token] = minSeq
	b.recomputeMinHeldLocked()
	return HoldToken(token)
}

func (b *Bus) Release(token HoldToken) bool {
	if b == nil || token == 0 {
		return false
	}
	b.holdMu.Lock()
	_, ok := b.holds[uint64(token)]
	if ok {
		delete(b.holds, uint64(token))
		b.recomputeMinHeldLocked()
	}
	b.holdMu.Unlock()
	return ok
}

func (b *Bus) recomputeMinHeldLocked() {
	var lowest int64
	for _, seq := range b.holds {
		if lowest == 0 || seq < lowest {
			lowest = seq
		}
	}
	b.minHeld.Store(lowest)
}

func (b *Bus) visibleCeiling(seq int64) int64 {
	if minHeld := b.minHeld.Load(); minHeld > 0 && seq >= minHeld {
		return minHeld - 1
	}
	return seq
}

func (b *Bus) isHeld(seq int64) bool {
	minHeld := b.minHeld.Load()
	return minHeld > 0 && seq >= minHeld
}

func (b *Bus) announcedUpTo(head int64) int64 {
	if !b.marked.Load() {
		return b.visibleCeiling(head)
	}
	return b.visibleCeiling(min(head, b.announced.Load()))
}

func (b *Bus) advanceAnnounced(seq int64) {
	for {
		cur := b.announced.Load()
		if cur >= seq {
			return
		}
		if b.announced.CompareAndSwap(cur, seq) {
			return
		}
	}
}

func (b *Bus) markHead() bool {
	_, head, err := b.store.Bounds()
	if err != nil {
		b.log("bus: reading log bounds to place the announce mark: %v", err)
		return false
	}
	b.advanceAnnounced(b.visibleCeiling(head))
	b.marked.Store(true)
	return true
}

func (b *Bus) announceLocked(fallback []Event) ([]string, bool) {
	if !b.marked.Load() {
		if !b.markHead() {
			for _, ev := range fallback {
				if b.isHeld(ev.Seq) {
					break
				}
				b.fanoutEphemeral(ev)
			}
			return nil, b.minHeld.Load() == 0
		}
	}
	var names []string
	for {
		announced := b.announced.Load()
		minHeld := b.minHeld.Load()
		limit := b.batchSize
		if minHeld > 0 {
			if announced >= minHeld-1 {
				return names, false
			}
			if rem := minHeld - 1 - announced; rem < int64(limit) {
				limit = int(rem)
			}
		}
		events, err := b.store.Since(announced, limit)
		if err != nil {
			b.log("bus: reading the log forward from seq %d to announce: %v", announced, err)
			for _, ev := range fallback {
				if b.isHeld(ev.Seq) {
					break
				}
				if ev.Seq > b.announced.Load() {
					b.fanoutEphemeral(ev)
					b.announced.Store(ev.Seq)
				}
			}
			return nil, b.minHeld.Load() == 0
		}
		if len(events) == 0 {
			return names, false
		}
		stoppedAtHold := false
		for _, ev := range events {
			if b.isHeld(ev.Seq) {
				stoppedAtHold = true
				break
			}
			b.fanoutEphemeral(ev)
			names = appendDistinct(names, ev.Name)
			b.announced.Store(ev.Seq)
		}
		if stoppedAtHold || len(events) < limit {
			return names, false
		}
	}
}

func appendDistinct(names []string, name string) []string {
	for _, existing := range names {
		if existing == name {
			return names
		}
	}
	return append(names, name)
}

func (b *Bus) fanoutEphemeral(ev Event) {
	b.mu.Lock()
	subs := make([]*ephemeralSub, 0, len(b.ephemeral))
	for _, s := range b.ephemeral {
		subs = append(subs, s)
	}
	b.mu.Unlock()

	for _, s := range subs {
		if s.filter.Matches(ev.Name) {
			s.fn(ev)
		}
	}
}

func (b *Bus) wakeDurablesFor(names []string, wakeAll bool) {
	if !wakeAll && len(names) == 0 {
		return
	}
	b.mu.Lock()
	ds := append([]*durable(nil), b.durables...)
	b.mu.Unlock()

	for _, d := range ds {
		if !wakeAll && !d.matchesAny(names) {
			continue
		}
		b.signal(d)
	}
}

func (b *Bus) Wake(name string) {
	b.mu.Lock()
	var found *durable
	for _, d := range b.durables {
		if d.name == name {
			found = d
			break
		}
	}
	b.mu.Unlock()
	if found == nil {
		return
	}
	b.signal(found)
}

func (b *Bus) Register(name string, filter Filter, h Handler) error {
	return b.register(name, filter, nil, h)
}

func (b *Bus) RegisterWithPreDrain(name string, filter Filter, pre PreDrain, h Handler) error {
	if pre == nil {
		return fmt.Errorf("bus: consumer %s needs a pre-drain hook", name)
	}
	return b.register(name, filter, pre, h)
}

func (b *Bus) register(name string, filter Filter, pre PreDrain, h Handler) error {
	if strings.TrimSpace(name) == "" {
		return errors.New("bus: consumer name is required")
	}
	if h == nil {
		return fmt.Errorf("bus: consumer %s needs a handler", name)
	}

	b.mu.Lock()
	defer b.mu.Unlock()
	for _, d := range b.durables {
		if d.name == name {
			return fmt.Errorf("bus: consumer %s already registered", name)
		}
	}
	if _, retiring := b.retiring[name]; retiring {
		return fmt.Errorf("bus: consumer %s is being unregistered; retry once it is gone", name)
	}
	d := b.newDurable(name, filter, pre, h)

	if !b.started || b.store == nil {
		b.durables = append(b.durables, d)
		return nil
	}

	_, head, err := b.store.Bounds()
	if err != nil {
		d.cancel()
		return fmt.Errorf("bus: reading log bounds to register %s: %w", name, err)
	}
	if err := b.initConsumer(d, b.announcedUpTo(head)); err != nil {
		d.cancel()
		return err
	}
	b.durables = append(b.durables, d)
	b.launchLocked(d)
	return nil
}

func (b *Bus) Unregister(name string) error {
	b.mu.Lock()
	var (
		found *durable
		wait  bool
	)
	for i, d := range b.durables {
		if d.name != name {
			continue
		}
		found = d
		wait = d.launched
		b.durables = append(b.durables[:i], b.durables[i+1:]...)
		break
	}
	b.retiring[name] = struct{}{}
	b.mu.Unlock()
	defer func() {
		b.mu.Lock()
		delete(b.retiring, name)
		b.mu.Unlock()
	}()

	if found != nil {
		found.retire()
		found.cancel()
		if wait {
			<-found.done
		}
	}

	if b.store == nil {
		return nil
	}
	if err := b.store.DeleteConsumer(name); err != nil {
		return fmt.Errorf("bus: deleting consumer %s: %w", name, err)
	}
	return nil
}

func (b *Bus) SetFilter(name string, filter Filter) error {
	b.mu.Lock()
	var found *durable
	for _, d := range b.durables {
		if d.name == name {
			found = d
			break
		}
	}
	started := b.started
	b.mu.Unlock()
	if found == nil {
		return fmt.Errorf("bus: consumer %s is not registered, so its filter cannot be changed", name)
	}
	if b.store != nil && started {
		existing, ok, err := b.store.GetConsumer(name)
		if err != nil {
			return fmt.Errorf("bus: reading consumer %s to change its filter: %w", name, err)
		}
		if !ok {
			return fmt.Errorf("bus: consumer %s has no registration to change", name)
		}
		if err := b.store.SaveConsumer(Consumer{
			Name:    name,
			Cursor:  existing.Cursor,
			Filter:  filter.String(),
			Enabled: existing.Enabled,
		}, b.now()); err != nil {
			return fmt.Errorf("bus: saving the filter of consumer %s: %w", name, err)
		}
	}
	found.setFilter(filter)
	return nil
}

func (b *Bus) Registered(name string) bool {
	b.mu.Lock()
	defer b.mu.Unlock()
	for _, d := range b.durables {
		if d.name == name {
			return true
		}
	}
	return false
}

func (b *Bus) newDurable(name string, filter Filter, pre PreDrain, h Handler) *durable {
	ctx, cancel := context.WithCancel(b.ctx)
	return &durable{
		name:     name,
		filter:   filter,
		handler:  h,
		preDrain: pre,
		wake:     make(chan struct{}, 1),
		ctx:      ctx,
		cancel:   cancel,
		done:     make(chan struct{}),
		enabled:  true,
	}
}

func (b *Bus) launchLocked(d *durable) {
	if b.stopped || b.ctx.Err() != nil {
		close(d.done)
		return
	}
	d.launched = true
	b.wg.Add(1)
	go func() {
		defer b.wg.Done()
		defer close(d.done)
		b.deliver(d)
	}()
}

func (b *Bus) Subscribe(filter Filter, fn func(Event)) func() {
	if fn == nil {
		return func() {}
	}
	b.mu.Lock()
	id := b.nextSubID
	b.nextSubID++
	b.ephemeral[id] = &ephemeralSub{filter: filter, fn: fn}
	b.mu.Unlock()

	return func() {
		b.mu.Lock()
		delete(b.ephemeral, id)
		b.mu.Unlock()
	}
}

func (b *Bus) Start() error {
	b.mu.Lock()
	defer b.mu.Unlock()
	if b.started {
		return nil
	}
	b.started = true

	if b.store == nil {
		return nil
	}

	_, head, err := b.store.Bounds()
	if err != nil {
		return fmt.Errorf("bus: reading log bounds: %w", err)
	}
	visibleHead := b.visibleCeiling(head)
	b.advanceAnnounced(visibleHead)
	b.marked.Store(true)

	for _, d := range b.durables {
		if err := b.initConsumer(d, visibleHead); err != nil {
			return err
		}
		b.launchLocked(d)
	}

	if b.stopped {
		return nil
	}
	b.wg.Add(1)
	go func() {
		defer b.wg.Done()
		b.retain()
	}()
	return nil
}

func (b *Bus) initConsumer(d *durable, head int64) error {
	existing, ok, err := b.store.GetConsumer(d.name)
	if err != nil {
		return fmt.Errorf("bus: loading consumer %s: %w", d.name, err)
	}
	now := b.now()
	if !ok {
		if err := b.store.SaveConsumer(Consumer{
			Name:    d.name,
			Cursor:  head,
			Filter:  d.filterExpr(),
			Enabled: true,
		}, now); err != nil {
			return fmt.Errorf("bus: registering consumer %s: %w", d.name, err)
		}
		d.setPosition(head, true)
		return nil
	}
	if err := b.store.SaveConsumer(Consumer{
		Name:    d.name,
		Cursor:  existing.Cursor,
		Filter:  d.filterExpr(),
		Enabled: existing.Enabled,
	}, now); err != nil {
		return fmt.Errorf("bus: updating consumer %s: %w", d.name, err)
	}
	d.setPosition(existing.Cursor, existing.Enabled)
	if existing.Enabled && existing.Cursor < head {
		b.signal(d)
	}
	return nil
}

func (b *Bus) Stop() {
	b.holdMu.Lock()
	b.holdsClosed = true
	b.holds = nil
	b.minHeld.Store(0)
	b.holdMu.Unlock()

	b.mu.Lock()
	b.stopped = true
	b.mu.Unlock()

	b.cancel()
	b.wg.Wait()
}

func (b *Bus) deliver(d *durable) {
	timer := b.clock.NewTimer(DeliverTimer, b.pollInterval)
	defer timer.Stop()
	defer func() { d.takeBusy()() }()

	retrying := false
	for {
		select {
		case <-d.ctx.Done():
			return
		case <-d.wake:
			if retrying {
				d.takeBusy()()
				continue
			}
		case <-timer.C():
		}

		release := d.takeBusy()
		failures := d.drainFailures()
		wait := b.pollInterval
		retrying = false
		if err := b.drain(d); err != nil {
			if d.ctx.Err() != nil {
				release()
				return
			}
			wait, retrying = backoff(b.retryBase, b.retryCap, failures+1), true
			d.recordFailure(err.Error(), failures+1)
			b.log("bus: consumer %s stalled at seq %d (attempt %d, retry in %s): %v",
				d.name, d.position()+1, failures+1, wait, err)
		}
		timer.Reset(wait)
		release()
	}
}

func (b *Bus) signal(d *durable) {
	d.mu.Lock()
	if d.busy == nil && d.ctx.Err() == nil {
		d.busy = b.clock.Hold()
	}
	d.mu.Unlock()
	select {
	case d.wake <- struct{}{}:
	default:
	}
}

func (d *durable) takeBusy() (release func()) {
	d.mu.Lock()
	defer d.mu.Unlock()
	release, d.busy = d.busy, nil
	if release == nil {
		return func() {}
	}
	return release
}

func (b *Bus) drain(d *durable) error {
	if err := b.drainEnabled(d); !errors.Is(err, errDisabled) {
		return err
	}
	return nil
}

func (b *Bus) drainEnabled(d *durable) error {
	prepare := func() (bool, error) {
		rec, ok, err := b.store.GetConsumer(d.name)
		if err != nil {
			return false, fmt.Errorf("reading registration: %w", err)
		}
		if !ok {
			return false, fmt.Errorf("registration for %s disappeared", d.name)
		}
		d.setPosition(rec.Cursor, rec.Enabled)
		if !rec.Enabled {
			return false, nil
		}

		earliest, head, err := b.store.Bounds()
		if err != nil {
			return false, fmt.Errorf("reading log bounds: %w", err)
		}
		visibleHead := b.announcedUpTo(head)
		var gap *Gap
		if d.position() < earliest-1 {
			gap = &Gap{
				Cursor: d.position(), Earliest: earliest, Head: visibleHead,
				Missed: earliest - 1 - d.position(),
			}
		}
		if d.preDrain == nil {
			if gap != nil {
				if err := b.reconcileGap(d, *gap); err != nil {
					return false, err
				}
			}
			return true, nil
		}
		if err := d.preDrain(d.ctx, rec, gap); err != nil {
			return false, fmt.Errorf("before draining: %w", err)
		}
		rec, ok, err = b.store.GetConsumer(d.name)
		if err != nil {
			return false, fmt.Errorf("reading registration after pre-drain: %w", err)
		}
		if !ok {
			return false, fmt.Errorf("registration for %s disappeared during pre-drain", d.name)
		}
		d.setPosition(rec.Cursor, rec.Enabled)
		return rec.Enabled, nil
	}

	if d.preDrain == nil {
		ready, err := prepare()
		if err != nil || !ready {
			return err
		}
	}

	lastCheck := b.now()
	killed := func() (bool, error) {
		if b.now().Sub(lastCheck) < b.pollInterval {
			return false, nil
		}
		lastCheck = b.now()
		rec, ok, err := b.store.GetConsumer(d.name)
		if err != nil {
			return false, fmt.Errorf("reading registration: %w", err)
		}
		if !ok {
			return false, fmt.Errorf("registration for %s disappeared", d.name)
		}
		d.setEnabled(rec.Enabled)
		return !rec.Enabled, nil
	}

	for {
		if d.ctx.Err() != nil {
			return nil
		}
		if d.preDrain != nil {
			ready, err := prepare()
			if err != nil || !ready {
				return err
			}
		}
		cursor := d.position()
		fence := int64(-1)
		if b.marked.Load() {
			fence = b.visibleCeiling(b.announced.Load())
			if cursor >= fence {
				d.clearFailure()
				return nil
			}
		} else if minHeld := b.minHeld.Load(); minHeld > 0 {
			fence = minHeld - 1
			if cursor >= fence {
				d.clearFailure()
				return nil
			}
		}
		limit := b.batchSize
		if fence >= 0 && fence-cursor < int64(limit) {
			limit = int(fence - cursor)
		}
		events, err := b.store.Since(cursor, limit)
		if err != nil {
			return fmt.Errorf("reading log: %w", err)
		}
		if fence >= 0 {
			n := 0
			for _, ev := range events {
				if ev.Seq > fence || b.isHeld(ev.Seq) {
					break
				}
				events[n] = ev
				n++
			}
			events = events[:n]
		}
		if len(events) == 0 {
			d.clearFailure()
			return nil
		}

		var skipped int64
		for _, ev := range events {
			if d.ctx.Err() != nil {
				return nil
			}
			stop, err := killed()
			if err != nil {
				return err
			}
			if stop {
				return nil
			}
			if !d.matches(ev.Name) {
				skipped = ev.Seq
				continue
			}
			if skipped != 0 {
				if err := b.advance(d, skipped); err != nil {
					return err
				}
				skipped = 0
			}
			if err := d.handler(d.ctx, ev); err != nil {
				if d.ctx.Err() != nil {
					return nil
				}
				return fmt.Errorf("handling %s (seq %d): %w", ev.Name, ev.Seq, err)
			}
			pausepoint.At(pausepoint.BusEventHandled)
			if err := b.advance(d, ev.Seq); err != nil {
				return err
			}
			d.clearFailure()
		}
		if skipped != 0 {
			if err := b.advance(d, skipped); err != nil {
				return err
			}
			d.clearFailure()
		}
		if len(events) < b.batchSize {
			return nil
		}
	}
}

var errDisabled = errors.New("consumer is disabled")

func (b *Bus) reconcileGap(d *durable, gap Gap) error {
	b.log("bus: consumer %s resumed at head %d; %d event(s) were trimmed before its cursor %d",
		d.name, gap.Head, gap.Missed, gap.Cursor)
	return b.advance(d, gap.Head)
}

func (b *Bus) advance(d *durable, seq int64) error {
	if d.isRetired() {
		return nil
	}
	applied, err := b.store.SetCursor(d.name, seq, b.now())
	if err != nil {
		return fmt.Errorf("persisting cursor: %w", err)
	}
	if !applied {
		d.setEnabled(false)
		return errDisabled
	}
	d.setCursor(seq)
	pausepoint.At(pausepoint.BusCursorAdvanced)
	return nil
}

func (b *Bus) retain() {
	timer := b.clock.NewTimer(trimTimer, b.trimInterval)
	defer timer.Stop()
	for {
		select {
		case <-b.ctx.Done():
			return
		case <-timer.C():
			_, _ = b.Trim()
			b.ReportLoudProducers()
			timer.Reset(b.trimInterval)
		}
	}
}

func (b *Bus) ReportLoudProducers() {
	if b.store == nil {
		return
	}
	status, err := b.Status()
	if err != nil {
		b.log("bus: reading the log to check producer rates: %v", err)
		return
	}
	for _, h := range status.Health {
		if h.Kind == HealthProducerSurging {
			b.log("bus: %s", h.Message)
		}
	}
}

func (b *Bus) Trim() (int, error) {
	if b.store == nil {
		return 0, nil
	}
	var (
		removed int
		failed  error
	)
	n, err := b.store.Trim(b.now().Add(-b.retention))
	if err != nil {
		failed = fmt.Errorf("retention pass: %w", err)
		b.log("bus: retention pass failed: %v", err)
	} else {
		removed += n
		if n > 0 {
			b.log("bus: trimmed %d event(s) older than %s", n, b.retention)
		}
	}
	compacted, err := b.compact()
	if err != nil && failed == nil {
		failed = err
	}
	return removed + compacted, failed
}

func (b *Bus) compact() (int, error) {
	if len(b.compactable) == 0 {
		return 0, nil
	}
	floor, err := b.consumerFloor()
	if err != nil {
		b.log("bus: compaction pass failed: %v", err)
		return 0, fmt.Errorf("compaction pass: %w", err)
	}
	n, err := b.store.Compact(b.compactable, floor)
	if err != nil {
		b.log("bus: compaction pass failed: %v", err)
		return 0, fmt.Errorf("compaction pass: %w", err)
	}
	if n > 0 {
		b.log("bus: compacted %d superseded event(s) at or below seq %d", n, floor)
	}
	return n, nil
}

func (b *Bus) consumerFloor() (int64, error) {
	rows, err := b.store.ListConsumers()
	if err != nil {
		return 0, fmt.Errorf("listing consumers: %w", err)
	}
	floor := int64(-1)
	for _, c := range rows {
		if !c.Enabled && !c.PinsRetention {
			continue
		}
		if floor < 0 || c.Cursor < floor {
			floor = c.Cursor
		}
	}
	if floor >= 0 {
		return floor, nil
	}
	_, head, err := b.store.Bounds()
	if err != nil {
		return 0, fmt.Errorf("reading log bounds: %w", err)
	}
	return head, nil
}

func (d *durable) matches(name string) bool {
	d.mu.Lock()
	defer d.mu.Unlock()
	return d.filter.Matches(name)
}

func (d *durable) matchesAny(names []string) bool {
	d.mu.Lock()
	defer d.mu.Unlock()
	for _, name := range names {
		if d.filter.Matches(name) {
			return true
		}
	}
	return false
}

func (d *durable) filterExpr() string {
	d.mu.Lock()
	defer d.mu.Unlock()
	return d.filter.String()
}

func (d *durable) setFilter(f Filter) {
	d.mu.Lock()
	d.filter = f
	d.mu.Unlock()
}

func (d *durable) position() int64 {
	d.mu.Lock()
	defer d.mu.Unlock()
	return d.cursor
}

func (d *durable) setCursor(seq int64) {
	d.mu.Lock()
	d.cursor = seq
	d.mu.Unlock()
}

func (d *durable) setPosition(cursor int64, enabled bool) {
	d.mu.Lock()
	d.cursor = cursor
	d.enabled = enabled
	d.mu.Unlock()
}

func (d *durable) setEnabled(enabled bool) {
	d.mu.Lock()
	d.enabled = enabled
	d.mu.Unlock()
}

func (d *durable) retire() {
	d.mu.Lock()
	d.retired = true
	d.mu.Unlock()
}

func (d *durable) isRetired() bool {
	d.mu.Lock()
	defer d.mu.Unlock()
	return d.retired
}

func (d *durable) recordFailure(reason string, count int) {
	d.mu.Lock()
	defer d.mu.Unlock()
	if d.retired {
		return
	}
	d.stalled = reason
	d.failures = count
}

func (d *durable) clearFailure() {
	d.mu.Lock()
	d.stalled = ""
	d.failures = 0
	d.mu.Unlock()
}

func (d *durable) drainFailures() int {
	d.mu.Lock()
	defer d.mu.Unlock()
	return d.failures
}

func (d *durable) stallReason() string {
	d.mu.Lock()
	defer d.mu.Unlock()
	return d.stalled
}

func backoff(base, ceiling time.Duration, attempt int) time.Duration {
	if attempt < 1 {
		attempt = 1
	}
	d := base
	for i := 1; i < attempt; i++ {
		d *= 2
		if d >= ceiling {
			return ceiling
		}
	}
	if d > ceiling {
		return ceiling
	}
	return d
}

func pinAlarmAgeOrDefault(v time.Duration) time.Duration {
	if v == 0 {
		return DefaultPinAlarmAge
	}
	return v
}

const RetentionEnv = "ATTN_BUS_RETENTION"

func RetentionFromEnv(log LogFunc) time.Duration {
	if log == nil {
		log = func(string, ...interface{}) {}
	}
	raw := strings.TrimSpace(os.Getenv(RetentionEnv))
	if raw == "" {
		return DefaultRetention
	}
	window, err := time.ParseDuration(raw)
	if err != nil {
		log("bus: %s=%q is not a duration (%v); using the default %s",
			RetentionEnv, raw, err, DefaultRetention)
		return DefaultRetention
	}
	if window <= 0 {
		log("bus: %s=%q is not a positive window; using the default %s",
			RetentionEnv, raw, DefaultRetention)
		return DefaultRetention
	}
	log("bus: retention window set to %s by %s (default %s)", window, RetentionEnv, DefaultRetention)
	return window
}

const PinAlarmAgeEnv = "ATTN_BUS_PIN_ALARM_AGE"

func PinAlarmAgeFromEnv(log LogFunc) time.Duration {
	if log == nil {
		log = func(string, ...interface{}) {}
	}
	raw := strings.TrimSpace(os.Getenv(PinAlarmAgeEnv))
	if raw == "" {
		return DefaultPinAlarmAge
	}
	age, err := time.ParseDuration(raw)
	if err != nil {
		log("bus: %s=%q is not a duration (%v); using the default %s",
			PinAlarmAgeEnv, raw, err, DefaultPinAlarmAge)
		return DefaultPinAlarmAge
	}
	if age <= 0 {
		log("bus: %s=%q — the retention-pin alarm is off; a stuck consumer will grow the log unannounced",
			PinAlarmAgeEnv, raw)
		return -1
	}
	log("bus: retention-pin alarm set to %s by %s (default %s)", age, PinAlarmAgeEnv, DefaultPinAlarmAge)
	return age
}

func nonZeroDuration(v, fallback time.Duration) time.Duration {
	if v <= 0 {
		return fallback
	}
	return v
}

func nonZeroInt(v, fallback int) int {
	if v <= 0 {
		return fallback
	}
	return v
}
