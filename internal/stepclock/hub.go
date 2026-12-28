package stepclock

import (
	"bufio"
	"context"
	"encoding/json"
	"fmt"
	"maps"
	"net"
	"slices"
	"strconv"
	"strings"
	"sync"
	"time"
)

type Hub struct {
	socket   string
	listener net.Listener
	pending  pending[peerTimer]
	accepted chan struct{}
	workers  sync.WaitGroup
	mu       sync.Mutex
	peers    map[*peer]struct{}
	stopped  map[int]bool
	stepping sync.Mutex
	steps    []step
	stepped  time.Duration
	firing   sync.Mutex
	settled  chan struct{}
	holds    map[*hold]struct{}
	awaiting map[receiptKey][]*hold
	between  map[*betweenReceipts]struct{}
	received map[receiptKey]int
	receipts int
}

type betweenReceipts struct {
	pid         int
	from, until string
	held        *hold
}

type hold struct {
	name     string
	receipt  receiptKey
	awaiting bool
}

type receiptKey struct {
	pid int
	tag string
}

type peerTimer struct {
	peer *peer
	id   string
}

type peer struct {
	conn       net.Conn
	pid        int
	ready      bool
	busy       bool
	unanswered map[string][]chan struct{}
	readings   []chan time.Time
	holders    []chan []string
	done       chan struct{}
	err        error
}

func Listen(socket string) (*Hub, error) {
	listener, err := net.Listen("unix", socket)
	if err != nil {
		return nil, err
	}
	h := &Hub{socket: socket, listener: listener, pending: newPending[peerTimer](), accepted: make(chan struct{}), peers: make(map[*peer]struct{}), stopped: make(map[int]bool), steps: []step{}, settled: make(chan struct{}), holds: make(map[*hold]struct{}), awaiting: make(map[receiptKey][]*hold), between: make(map[*betweenReceipts]struct{}), received: make(map[receiptKey]int)}
	go func() {
		defer close(h.accepted)
		for {
			conn, err := listener.Accept()
			if err != nil {
				return
			}
			p := &peer{conn: conn, unanswered: make(map[string][]chan struct{}), done: make(chan struct{})}
			h.mu.Lock()
			h.peers[p] = struct{}{}
			h.mu.Unlock()
			h.workers.Go(func() { h.admit(p) })
		}
	}()
	return h, nil
}

func (h *Hub) Env() string { return EnvSocket + "=" + h.socket }

func (h *Hub) admit(p *peer) {
	defer func() {
		p.conn.Close()
		h.mu.Lock()
		delete(h.peers, p)
		h.markSettledLocked()
		for key, queue := range h.awaiting {
			if key.pid == p.pid {
				for _, held := range slices.Clone(queue) {
					h.releaseLocked(held)
				}
			}
		}
		for span := range h.between {
			if span.pid == p.pid {
				h.endSpanLocked(span)
			}
		}
		maps.DeleteFunc(h.received, func(key receiptKey, _ int) bool { return key.pid == p.pid })
		for _, key := range h.pending.armed() {
			if key.peer == p {
				h.pending.disarm(key)
			}
		}
		h.mu.Unlock()
		close(p.done)
	}()
	reader := bufio.NewReader(p.conn)
	line, err := reader.ReadString('\n')
	if err != nil {
		p.err = err
		return
	}
	greeting, asksSteps := strings.CutSuffix(strings.TrimSpace(line), askSteps)
	command, pid, _ := strings.Cut(greeting, " ")
	if p.pid, p.err = strconv.Atoi(pid); command != "ready" || p.err != nil {
		p.err = fmt.Errorf("invalid stepped clock greeting %q", strings.TrimSpace(line))
		return
	}
	h.mu.Lock()
	p.ready = true
	if asksSteps {
		var steps []byte
		if steps, p.err = json.Marshal(h.steps); p.err == nil {
			_, p.err = fmt.Fprintf(p.conn, "stepped %s\n", steps)
		}
	}
	h.mu.Unlock()
	if p.err != nil {
		return
	}
	for {
		line, err := reader.ReadString('\n')
		if err != nil {
			p.err = err
			return
		}
		if holders, ok := strings.CutPrefix(line, "holders "); ok && h.tellHolders(p, holders) {
			continue
		}
		fields := strings.Fields(line)
		if !h.apply(p, fields) {
			p.err = fmt.Errorf("process %d sent %q", p.pid, strings.TrimSpace(line))
			return
		}
	}
}

func (h *Hub) apply(p *peer, fields []string) bool {
	switch {
	case len(fields) == 4 && fields[0] == "armed":
		d, err := time.ParseDuration(fields[3])
		if err != nil {
			return false
		}
		h.mu.Lock()
		h.pending.arm(peerTimer{p, fields[1]}, Name(fields[2]), d)
		h.mu.Unlock()
	case len(fields) == 2 && fields[0] == "disarmed":
		h.mu.Lock()
		h.pending.disarm(peerTimer{p, fields[1]})
		h.mu.Unlock()
	case len(fields) == 2 && (fields[0] == "advanced" || fields[0] == "fired"):
		return h.answer(p, fields[0])
	case len(fields) == 2 && fields[0] == "now":
		now, err := time.Parse(time.RFC3339Nano, fields[1])
		if err != nil {
			return false
		}
		return h.read(p, now)
	case len(fields) == 2 && fields[0] == "receipt":
		h.mu.Lock()
		h.receipts++
		h.received[receiptKey{p.pid, fields[1]}] = h.receipts
		if queue := h.awaiting[receiptKey{p.pid, fields[1]}]; len(queue) > 0 {
			h.releaseLocked(queue[0])
		}
		for span := range h.between {
			switch {
			case span.pid != p.pid:
			case span.from == fields[1]:
				h.holds[span.held] = struct{}{}
			case span.until == fields[1]:
				h.releaseLocked(span.held)
			}
		}
		h.mu.Unlock()
	case len(fields) == 1 && (fields[0] == "busy" || fields[0] == "idle"):
		h.mu.Lock()
		p.busy = fields[0] == "busy"
		h.markSettledLocked()
		h.mu.Unlock()
	default:
		return false
	}
	return true
}

func (h *Hub) answer(p *peer, answer string) bool {
	h.mu.Lock()
	defer h.mu.Unlock()
	oldest := p.unanswered[answer]
	if len(oldest) == 0 {
		return false
	}
	close(oldest[0])
	p.unanswered[answer] = oldest[1:]
	return true
}

func (h *Hub) read(p *peer, now time.Time) bool {
	h.mu.Lock()
	defer h.mu.Unlock()
	if len(p.readings) == 0 {
		return false
	}
	p.readings[0] <- now
	p.readings = p.readings[1:]
	return true
}

func (h *Hub) tellHolders(p *peer, told string) bool {
	var holders []string
	if err := json.Unmarshal([]byte(told), &holders); err != nil {
		return false
	}
	h.mu.Lock()
	defer h.mu.Unlock()
	if len(p.holders) == 0 {
		return false
	}
	p.holders[0] <- holders
	p.holders = p.holders[1:]
	return true
}

// Holders names what holds each busy process: the line of the daemon that took the hold, and for how long. It asks only
// the daemon, which is the one process that reports busy.
func (h *Hub) Holders(ctx context.Context) []string {
	asked := make(map[*peer]chan []string)
	h.mu.Lock()
	for p := range h.peers {
		if p.busy && !h.stopped[p.pid] {
			asked[p] = make(chan []string, 1)
			p.holders = append(p.holders, asked[p])
		}
	}
	h.mu.Unlock()
	var holders []string
	for p, told := range asked {
		if _, err := fmt.Fprintln(p.conn, "holders"); err != nil {
			holders = append(holders, fmt.Sprintf("process %d could not be asked: %v", p.pid, err))
			continue
		}
		select {
		case names := <-told:
			for _, name := range names {
				holders = append(holders, fmt.Sprintf("process %d: %s", p.pid, name))
			}
		case <-p.done:
			holders = append(holders, fmt.Sprintf("process %d left before it told what holds it", p.pid))
		case <-ctx.Done():
			holders = append(holders, fmt.Sprintf("process %d did not tell what holds it", p.pid))
		}
	}
	return holders
}

// Wall is real time moved by the steps so far, as Clock.Wall is in every process on the hub.
func (h *Hub) Wall() time.Time {
	h.mu.Lock()
	defer h.mu.Unlock()
	return time.Now().Add(h.stepped)
}

// Now asks the process pid for its clock reading: when it started, moved by every step since.
func (h *Hub) Now(ctx context.Context, pid int) (time.Time, error) {
	h.mu.Lock()
	var asked *peer
	for p := range h.peers {
		if p.ready && p.pid == pid {
			asked = p
		}
	}
	h.mu.Unlock()
	if asked == nil {
		return time.Time{}, fmt.Errorf("process %d is not on the stepped clock", pid)
	}
	return h.readClock(ctx, asked)
}

func (h *Hub) readClock(ctx context.Context, asked *peer) (time.Time, error) {
	pid := asked.pid
	reading := make(chan time.Time, 1)
	h.mu.Lock()
	asked.readings = append(asked.readings, reading)
	h.mu.Unlock()
	if _, err := fmt.Fprintln(asked.conn, "now"); err != nil {
		return time.Time{}, fmt.Errorf("ask process %d for its time: %w", pid, err)
	}
	select {
	case now := <-reading:
		return now, nil
	case <-asked.done:
		return time.Time{}, fmt.Errorf("process %d left before it told its time", pid)
	case <-ctx.Done():
		return time.Time{}, fmt.Errorf("process %d did not tell its time", pid)
	}
}

func (h *Hub) Advance(ctx context.Context, d time.Duration) error {
	h.stepping.Lock()
	defer h.stepping.Unlock()
	h.mu.Lock()
	h.pending.mark()
	h.stepped += d
	h.steps = append(h.steps, step{At: time.Now(), By: d})
	asked := h.askLocked("advanced")
	h.mu.Unlock()
	return command(ctx, asked, fmt.Sprintf("advance %s", d))
}

func (h *Hub) Fire(ctx context.Context, name Name) error {
	h.firing.Lock()
	defer h.firing.Unlock()
	h.mu.Lock()
	asked := h.askLocked("fired")
	h.mu.Unlock()
	return command(ctx, asked, fmt.Sprintf("fire %s", name))
}

// Stopped marks the process pid as stopped, such as by SIGSTOP, so steps neither ask it nor wait for its answer until
// it is marked running again.
func (h *Hub) Stopped(pid int, stopped bool) {
	h.mu.Lock()
	defer h.mu.Unlock()
	if stopped {
		h.stopped[pid] = true
	} else {
		delete(h.stopped, pid)
	}
}

func (h *Hub) askLocked(answer string) map[*peer]chan struct{} {
	asked := make(map[*peer]chan struct{}, len(h.peers))
	for p := range h.peers {
		if p.ready && !h.stopped[p.pid] {
			asked[p] = make(chan struct{})
			p.unanswered[answer] = append(p.unanswered[answer], asked[p])
		}
	}
	return asked
}

func command(ctx context.Context, asked map[*peer]chan struct{}, command string) error {
	for p := range asked {
		if _, err := fmt.Fprintln(p.conn, command); err != nil {
			select {
			case <-p.done:
				continue
			case <-ctx.Done():
				return fmt.Errorf("%s in process %d: %w", command, p.pid, err)
			}
		}
	}
	for p, answered := range asked {
		select {
		case <-answered:
		case <-p.done:
		case <-ctx.Done():
			return fmt.Errorf("process %d did not answer %s", p.pid, command)
		}
	}
	return nil
}

func (h *Hub) FireEach(ctx context.Context, name Name) {
	for h.pending.awaitArmed(ctx, &h.mu, name, 0) {
		if h.Fire(ctx, name) != nil {
			return
		}
	}
}

func (h *Hub) AwaitArmed(ctx context.Context, name Name) bool {
	return h.pending.awaitArmed(ctx, &h.mu, name, 0)
}

func (h *Hub) Armings() uint64 {
	h.mu.Lock()
	defer h.mu.Unlock()
	return h.pending.revision
}

func (h *Hub) AwaitArmedSince(ctx context.Context, name Name, armings uint64) bool {
	return h.pending.awaitArmed(ctx, &h.mu, name, armings)
}

// AwaitDisarmed waits until no process has a timer named name armed: each fired, was stopped, or went with its process.
func (h *Hub) AwaitDisarmed(ctx context.Context, name Name) bool {
	return h.pending.awaitDisarmed(ctx, &h.mu, name)
}

func (h *Hub) AwaitTimer(ctx context.Context, name Name) ([]string, bool) {
	h.stepping.Lock()
	defer h.stepping.Unlock()
	return h.pending.await(ctx, &h.mu, name)
}

// Hold keeps AwaitIdle waiting, as a process's busy report does, until release is called. AwaitIdle names it by name
// when it gives up.
func (h *Hub) Hold(name string) (release func()) {
	return h.hold(&hold{name: name})
}

// HoldUntilReceipt holds the hub as Hold does until process pid sends a receipt tagged tag, or until release is called
// or the process leaves. Receipts end the holds awaiting one process and tag in the order the holds were taken.
func (h *Hub) HoldUntilReceipt(name string, pid int, tag string) (release func()) {
	return h.hold(&hold{name: name, receipt: receiptKey{pid, tag}, awaiting: true})
}

// HoldUntilReceived holds the hub as HoldUntilReceipt does, unless process pid has already sent a receipt tagged tag or is
// not on the hub.
func (h *Hub) HoldUntilReceived(name string, pid int, tag string) {
	h.mu.Lock()
	defer h.mu.Unlock()
	key := receiptKey{pid, tag}
	if h.received[key] > 0 {
		return
	}
	for p := range h.peers {
		if p.ready && p.pid == pid {
			held := &hold{name: name, receipt: key, awaiting: true}
			h.holds[held] = struct{}{}
			h.awaiting[key] = append(h.awaiting[key], held)
			return
		}
	}
}

// HoldBetweenReceipts holds the hub as Hold does from each receipt tagged from until the next one tagged until, both sent
// by process pid. It starts held unless the last of the two the process has sent is until, and it ends for good when stop
// is called or the process leaves.
func (h *Hub) HoldBetweenReceipts(name string, pid int, from, until string) (stop func()) {
	span := &betweenReceipts{pid: pid, from: from, until: until, held: &hold{name: name}}
	h.mu.Lock()
	defer h.mu.Unlock()
	for p := range h.peers {
		if p.ready && p.pid == pid {
			h.between[span] = struct{}{}
			if h.received[receiptKey{pid, until}] <= h.received[receiptKey{pid, from}] {
				h.holds[span.held] = struct{}{}
			}
		}
	}
	return func() {
		h.mu.Lock()
		defer h.mu.Unlock()
		h.endSpanLocked(span)
	}
}

func (h *Hub) endSpanLocked(span *betweenReceipts) {
	delete(h.between, span)
	h.releaseLocked(span.held)
}

func (h *Hub) hold(held *hold) (release func()) {
	h.mu.Lock()
	h.holds[held] = struct{}{}
	if held.awaiting {
		h.awaiting[held.receipt] = append(h.awaiting[held.receipt], held)
	}
	h.mu.Unlock()
	return func() {
		h.mu.Lock()
		defer h.mu.Unlock()
		h.releaseLocked(held)
	}
}

func (h *Hub) releaseLocked(held *hold) {
	if _, ok := h.holds[held]; !ok {
		return
	}
	delete(h.holds, held)
	if held.awaiting {
		queue := slices.DeleteFunc(h.awaiting[held.receipt], func(other *hold) bool { return other == held })
		if len(queue) == 0 {
			delete(h.awaiting, held.receipt)
		} else {
			h.awaiting[held.receipt] = queue
		}
	}
	h.markSettledLocked()
}

// AwaitReleased waits until the hub has no hold named name, whatever else holds it. A caller that holds the hub itself
// cannot use AwaitIdle.
func (h *Hub) AwaitReleased(ctx context.Context, name string) bool {
	for {
		h.mu.Lock()
		held, settled := slices.Contains(h.heldLocked(), name), h.settled
		h.mu.Unlock()
		if !held {
			return true
		}
		select {
		case <-settled:
		case <-ctx.Done():
			return false
		}
	}
}

// Held names the holds the test has not released.
func (h *Hub) Held() []string {
	h.mu.Lock()
	defer h.mu.Unlock()
	return h.heldLocked()
}

func (h *Hub) heldLocked() []string {
	names := make([]string, 0, len(h.holds))
	for held := range h.holds {
		names = append(names, held.name)
	}
	slices.Sort(names)
	return names
}

// AwaitIdle waits until no process has jobs in hand and the test holds nothing. It first reads each running process's
// clock, so it has read every busy report a process sent before the call. When ctx ends first, it names what was busy.
func (h *Hub) AwaitIdle(ctx context.Context) ([]string, bool) {
	h.mu.Lock()
	var running []*peer
	for p := range h.peers {
		if p.ready && !h.stopped[p.pid] {
			running = append(running, p)
		}
	}
	h.mu.Unlock()
	for _, p := range running {
		_, _ = h.readClock(ctx, p)
	}
	for {
		h.mu.Lock()
		var busy []string
		for p := range h.peers {
			if p.busy {
				busy = append(busy, fmt.Sprintf("process %d", p.pid))
			}
		}
		busy = append(busy, h.heldLocked()...)
		settled := h.settled
		h.mu.Unlock()
		if len(busy) == 0 {
			return nil, true
		}
		select {
		case <-settled:
		case <-ctx.Done():
			return busy, false
		}
	}
}

func (h *Hub) markSettledLocked() {
	close(h.settled)
	h.settled = make(chan struct{})
}

func (h *Hub) Close() {
	_ = h.listener.Close()
	<-h.accepted
	h.mu.Lock()
	for p := range h.peers {
		_ = p.conn.Close()
	}
	h.mu.Unlock()
	h.workers.Wait()
}
