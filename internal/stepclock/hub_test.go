package stepclock_test

import (
	"bufio"
	"context"
	"encoding/json"
	"fmt"
	"net"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/stepclock"
)

type steppedProcess struct {
	t      *testing.T
	hub    *stepclock.Hub
	conn   net.Conn
	reader *bufio.Reader
}

func dialHub(t *testing.T, hub *stepclock.Hub, socket string) *steppedProcess {
	t.Helper()
	conn, err := net.Dial("unix", socket)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { conn.Close() })
	return &steppedProcess{t: t, hub: hub, conn: conn, reader: bufio.NewReader(conn)}
}

func connectProcess(t *testing.T, hub *stepclock.Hub, socket string) *steppedProcess {
	t.Helper()
	process := dialHub(t, hub, socket)
	process.send("ready 1 steps")
	process.receive("stepped []")
	process.armAndAwait("booted")
	return process
}

func (p *steppedProcess) send(line string) {
	p.t.Helper()
	if _, err := fmt.Fprintln(p.conn, line); err != nil {
		p.t.Fatalf("send %q: %v", line, err)
	}
}

func (p *steppedProcess) armAndAwait(name stepclock.Name) {
	p.t.Helper()
	p.send(fmt.Sprintf("armed %s %s 1s", name, name))
	ctx, cancel := context.WithTimeout(context.Background(), fakeagent.HangGuard)
	defer cancel()
	if pending, ok := p.hub.AwaitTimer(ctx, name); !ok {
		p.t.Fatalf("the hub never read the process's timer %s; timers pending: %v", name, pending)
	}
}

func (p *steppedProcess) receive(want string) {
	p.t.Helper()
	line, err := p.reader.ReadString('\n')
	if err != nil {
		p.t.Fatalf("read %q: %v", want, err)
	}
	if line != want+"\n" {
		p.t.Fatalf("the process received %q, want %q", line, want)
	}
}

func (p *steppedProcess) advanceCancelledUnanswered() error {
	p.t.Helper()
	ctx, cancel := context.WithCancel(context.Background())
	defer cancel()
	returned := make(chan error, 1)
	go func() { returned <- p.hub.Advance(ctx, time.Second) }()
	p.receive("advance 1s")
	cancel()
	return <-returned
}

func listenHub(t *testing.T) (*stepclock.Hub, string) {
	t.Helper()
	dir, err := os.MkdirTemp("/tmp", "attn-clock-")
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { os.RemoveAll(dir) })
	socket := filepath.Join(dir, "clock.sock")
	hub, err := stepclock.Listen(socket)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() {
		closed := make(chan struct{})
		go func() {
			hub.Close()
			close(closed)
		}()
		select {
		case <-closed:
		case <-time.After(fakeagent.HangGuard):
			t.Errorf("hub.Close did not return within %s", fakeagent.HangGuard)
		}
	})
	return hub, socket
}

func TestAProcessThatJoinsAfterStepsIsToldEachOfThem(t *testing.T) {
	hub, socket := listenHub(t)
	ctx, cancel := context.WithTimeout(context.Background(), fakeagent.HangGuard)
	defer cancel()
	for _, step := range []time.Duration{time.Hour, 90 * time.Second} {
		if err := hub.Advance(ctx, step); err != nil {
			t.Fatal(err)
		}
	}
	restarted := dialHub(t, hub, socket)
	restarted.send("ready 2 steps")
	line, err := restarted.reader.ReadString('\n')
	if err != nil {
		t.Fatal(err)
	}
	var told []struct{ By time.Duration }
	if err := json.Unmarshal([]byte(strings.TrimPrefix(line, "stepped ")), &told); err != nil {
		t.Fatalf("the process was greeted with %q: %v", line, err)
	}
	if len(told) != 2 || told[0].By != time.Hour || told[1].By != 90*time.Second {
		t.Fatalf("the process was told of the steps %v, want an hour and then 90 seconds", told)
	}
}

func TestWhatAHostStampedIsMovedOnlyByTheStepsTakenBeforeIt(t *testing.T) {
	clock := stepclock.New()
	first := time.Now()
	clock.Advance(20 * time.Minute)
	second := time.Now()
	clock.Advance(time.Hour)
	third := time.Now()
	for _, stamp := range []struct {
		at    time.Time
		steps time.Duration
	}{{first, 0}, {second, 20 * time.Minute}, {third, 80 * time.Minute}} {
		if got := clock.WallAt(stamp.at).Sub(stamp.at); got != stamp.steps {
			t.Errorf("a stamp with %s of steps before it moved by %s", stamp.steps, got)
		}
	}
}

func TestAProcessOfAnOlderReleaseThatJoinsAfterStepsIsSentOnlyTheNextStep(t *testing.T) {
	hub, socket := listenHub(t)
	ctx, cancel := context.WithTimeout(context.Background(), fakeagent.HangGuard)
	defer cancel()
	if err := hub.Advance(ctx, time.Hour); err != nil {
		t.Fatal(err)
	}
	released := dialHub(t, hub, socket)
	released.send("ready 2")
	released.armAndAwait("booted")
	if err := released.advanceCancelledUnanswered(); err == nil {
		t.Fatal("the step returned before the process answered it")
	}
}

func TestAFireReachesAProcessWhoseArmedTimerTheHubHasNotReadYet(t *testing.T) {
	hub, socket := listenHub(t)
	process := connectProcess(t, hub, socket)
	fired := make(chan error, 1)
	go func() {
		ctx, cancel := context.WithTimeout(context.Background(), fakeagent.HangGuard)
		defer cancel()
		fired <- hub.Fire(ctx, "poll")
	}()
	received := make(chan string, 1)
	go func() {
		line, _ := process.reader.ReadString('\n')
		received <- line
	}()
	select {
	case err := <-fired:
		t.Fatalf("Fire returned %v without asking the process, which may have armed a poll it has not reported yet", err)
	case line := <-received:
		if line != "fire poll\n" {
			t.Fatalf("the process received %q, want fire poll", line)
		}
	}
	process.send("fired poll")
	if err := <-fired; err != nil {
		t.Fatalf("an answered Fire reported %v", err)
	}
}

func TestAnAdvanceItsCallerGaveUpOnNeitherStallsItsProcessNorAnswersTheNextAdvance(t *testing.T) {
	hub, socket := listenHub(t)
	process := connectProcess(t, hub, socket)

	for range 2 {
		if err := process.advanceCancelledUnanswered(); err == nil {
			t.Fatal("an Advance cancelled before the process answered reported success")
		}
	}
	process.send("advanced 1s")
	process.send("advanced 1s")
	process.armAndAwait("after-late-answers")

	if err := process.advanceCancelledUnanswered(); err == nil {
		t.Fatal("an Advance returned on the answer to an earlier Advance, before its process answered it")
	}
	process.send("advanced 1s")
	process.armAndAwait("after-third-answer")

	finished := make(chan error, 1)
	go func() {
		ctx, cancel := context.WithTimeout(context.Background(), fakeagent.HangGuard)
		defer cancel()
		finished <- hub.Advance(ctx, time.Second)
	}()
	process.receive("advance 1s")
	process.send("advanced 1s")
	if err := <-finished; err != nil {
		t.Fatalf("an answered Advance reported %v", err)
	}
}

func TestAwaitIdleWaitsForAProcessWhoseBusyReportTheHubHasNotReadYet(t *testing.T) {
	hub, socket := listenHub(t)
	process := connectProcess(t, hub, socket)
	idle := make(chan bool, 1)
	go func() {
		ctx, cancel := context.WithTimeout(context.Background(), fakeagent.HangGuard)
		defer cancel()
		_, ok := hub.AwaitIdle(ctx)
		idle <- ok
	}()
	received := make(chan string, 1)
	go func() {
		line, _ := process.reader.ReadString('\n')
		received <- line
	}()
	select {
	case <-idle:
		t.Fatal("AwaitIdle returned without hearing from the process, which may have reported busy in a line the hub has not read yet")
	case line := <-received:
		if line != "now\n" {
			t.Fatalf("the process received %q, want now", line)
		}
	}
	process.send("busy")
	process.send("now " + time.Now().Format(time.RFC3339Nano))
	process.armAndAwait("after-busy")
	select {
	case <-idle:
		t.Fatal("AwaitIdle returned while the process was busy")
	default:
	}
	process.send("idle")
	if !<-idle {
		t.Fatal("AwaitIdle gave up on a process that went idle")
	}
}

func TestAHoldAwaitingAReceiptEndsWithItsProcesssReceiptsInOrderOrWhenTheProcessLeaves(t *testing.T) {
	hub, socket := listenHub(t)
	process := connectProcess(t, hub, socket)
	hub.HoldUntilReceipt("first event", 1, "watch-1")
	hub.HoldUntilReceipt("second event", 1, "watch-1")
	hub.HoldUntilReceipt("third event", 1, "watch-1")
	releaseOther := hub.HoldUntilReceipt("another daemon's event", 2, "watch-1")
	process.send("receipt watch-2")
	process.send("receipt watch-1")
	process.armAndAwait("receipts-read")
	gaveUp, cancel := context.WithCancel(context.Background())
	cancel()
	if busy, idle := hub.AwaitIdle(gaveUp); idle || !slices.Equal(busy, []string{"another daemon's event", "second event", "third event"}) {
		t.Fatalf("after one receipt AwaitIdle named %v (idle %v), want all but the first event still held", busy, idle)
	}
	process.conn.Close()
	releaseOther()
	ctx, stop := context.WithTimeout(context.Background(), fakeagent.HangGuard)
	defer stop()
	if busy, idle := hub.AwaitIdle(ctx); !idle {
		t.Fatalf("AwaitIdle still named %v after the process left", busy)
	}
}

func TestAHoldBetweenReceiptsIsHeldFromEachFirstReceiptToTheNextSecondOne(t *testing.T) {
	hub, socket := listenHub(t)
	process := connectProcess(t, hub, socket)
	expect := func(when string, want ...string) {
		t.Helper()
		process.armAndAwait(stepclock.Name(strings.ReplaceAll(when, " ", "-")))
		if held := hub.Held(); !slices.Equal(held, want) {
			t.Fatalf("%s the hub is held by %v, want %v", when, held, want)
		}
	}
	stop := hub.HoldBetweenReceipts("the mod", 1, "away", "waiting")
	expect("at the start", "the mod")
	process.send("receipt waiting")
	expect("while it waits")
	process.send("receipt away")
	process.send("receipt away")
	expect("while it is away", "the mod")
	stop()
	process.send("receipt away")
	expect("after stop")
	process.send("receipt waiting")
	expect("once it waits again")
	hub.HoldBetweenReceipts("a mod that waited before the hold", 1, "away", "waiting")
	expect("while that mod waits")
	hub.HoldBetweenReceipts("the next mod", 1, "next-away", "next-waiting")
	expect("at the next mod's start", "the next mod")
	process.conn.Close()
	ctx, cancel := context.WithTimeout(context.Background(), fakeagent.HangGuard)
	defer cancel()
	if busy, idle := hub.AwaitIdle(ctx); !idle {
		t.Fatalf("AwaitIdle still named %v after the process left", busy)
	}
	hub.HoldBetweenReceipts("a mod of a process that left", 1, "away", "waiting")
	if held := hub.Held(); len(held) != 0 {
		t.Fatalf("the hub is held by %v for a process that left", held)
	}
}
