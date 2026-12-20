package daemon

import (
	"context"
	"fmt"
	"strings"
	"sync"
	"time"

	"github.com/victorarias/attn/internal/ask"
	"github.com/victorarias/attn/internal/chatlog"
	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/sessionmonitor"
	"github.com/victorarias/attn/internal/setting"
	"github.com/victorarias/attn/internal/store"
)

const (
	workerNoteDomain  = "worker-note"
	workerQuietMarker = "NO_REPLY"
	workerAskPost     = "wask/"
	workerStopPost    = "wstop/"
	workerAnswerPost  = "wanswer/"
)

type workerAsk struct {
	bot     protocol.SessionID
	worker  protocol.SessionID
	title   string
	subject string
	opened  time.Time
	inTurn  bool
	passed  bool
}

var spikeWorkers = struct {
	sync.Mutex
	asks    map[string]*workerAsk
	stopped map[protocol.SessionID]bool
	stops   int
}{asks: map[string]*workerAsk{}, stopped: map[protocol.SessionID]bool{}}

func (d *Daemon) speaksForWorkers() bool {
	return d.on(setting.SpikeBotSpeaksForWorkers)
}

func (d *Daemon) workerBot(worker *protocol.Session) protocol.SessionID {
	if worker == nil || !d.speaksForWorkers() {
		return ""
	}
	decorated := d.sessionForBroadcast(worker)
	if decorated == nil {
		return ""
	}
	bot := protocol.TrimID(protocol.Deref(decorated.DispatcherSessionID))
	if bot == "" {
		return ""
	}
	return d.botOfWorker(d.store.Get(bot))
}

func (d *Daemon) workerTitle(worker *protocol.Session) string {
	if decorated := d.sessionForBroadcast(worker); decorated != nil {
		worker = decorated
	}
	if seedID := protocol.Deref(worker.SeedID); seedID != "" {
		if seed, _, err := d.readSeed(seedID); err == nil && seed.Title != "" {
			return seed.Title
		}
	}
	if title := protocol.Deref(worker.Title); title != "" {
		return title
	}
	return worker.Label
}

func heldForBot(askID string) bool {
	spikeWorkers.Lock()
	defer spikeWorkers.Unlock()
	a := spikeWorkers.asks[askID]
	return a != nil && !a.passed
}

func (d *Daemon) workerAskOpened(worker *protocol.Session, opened protocol.Ask, markdown string) {
	bot := d.workerBot(worker)
	if bot == "" {
		return
	}
	title := d.workerTitle(worker)
	spikeWorkers.Lock()
	spikeWorkers.asks[opened.ID] = &workerAsk{bot: bot, worker: worker.ID, title: title, subject: opened.Subject, opened: time.Now(), inTurn: true}
	spikeWorkers.Unlock()
	note := workerAskNote(title, opened.ID, markdown)
	d.life.Go("workerAskNote", func() {
		_, err := d.tellBotAboutWorker(d.life.Context(), bot, "ask/"+opened.ID, note)
		spikeWorkers.Lock()
		a := spikeWorkers.asks[opened.ID]
		post := a != nil && a.passed
		if a != nil {
			a.inTurn = false
		}
		spikeWorkers.Unlock()
		if err != nil {
			d.logf("worker ask %s: %v", opened.ID, err)
		}
		if post {
			d.postWorkerAsk(bot, opened.ID, opened.Subject)
		}
	})
}

func workerAskNote(title, askID, markdown string) string {
	var b strings.Builder
	fmt.Fprintf(&b, "From your worker %q.\n\n", title)
	fmt.Fprintf(&b, "This is not the user's message, and the user has not seen it. Your worker %q asks this (ask %s):\n\n<worker-ask>\n%s\n</worker-ask>\n\n", title, askID, strings.TrimSpace(markdown))
	b.WriteString("Decide who answers it, by your standing instructions.\n\n")
	fmt.Fprintf(&b, "- If you know the answer, answer it yourself: `attn ask answer %s --choice \"<the choice's label>\"` (add `--text \"<why>\"` if it helps, or give only `--text` for a question with no choices). The worker gets your answer. Then reply exactly %s and nothing else, so the user sees nothing.\n", askID, workerQuietMarker)
	fmt.Fprintf(&b, "- If only the user can decide it, run `attn ask pass %s`, then write the user a short message in your own words: what the worker wants and why it needs them, and what you would pick if you have a view. The worker's question and its choices show under your message, and the user picks there, so do not list the choices.\n", askID)
	return b.String()
}

func (d *Daemon) tellBotAboutWorker(ctx context.Context, bot protocol.SessionID, key, note string) (string, error) {
	log, err := d.chatLog()
	if err != nil {
		return "", err
	}
	botLog := log.Chat(string(bot))
	last, err := botLog.Page(ctx, 0, 1)
	if err != nil {
		return "", err
	}
	var lastSeq int64
	if len(last.Entries) > 0 {
		lastSeq = last.Entries[0].Seq
	}
	head, err := botLog.Head(ctx)
	if err != nil {
		return "", err
	}
	started := time.Now()
	delivery := sessionmonitor.MaintenanceInput(sessionmonitor.Maintenance(workerNoteDomain), key, note, sessionmonitor.AtTurnBoundary)
	for {
		attempt := d.placeDelivery(ctx, bot, delivery)
		if attempt.Stage == sessionmonitor.Placed {
			break
		}
		if attempt.Stage == sessionmonitor.Failed {
			return "", fmt.Errorf("hand the worker note %s to the bot: %v", key, attempt.Err)
		}
		wait, ok := sessionmonitor.RetryDelay(attempt.Err)
		if !ok {
			wait = 2 * time.Second
		}
		d.logf("worker note %s: deferred (%v), retry in %s", key, attempt.Err, wait)
		select {
		case <-ctx.Done():
			return "", ctx.Err()
		case <-time.After(wait):
		}
	}
	d.logf("worker note %s: %d chars placed into %s", key, len(note), bot)
	taken, end, message, err := routineNoteAnswer(ctx, botLog, lastSeq, head.Position, "u/"+workerNoteDomain+"/"+key)
	if err != nil {
		return "", err
	}
	quiet := strings.TrimSpace(message) == workerQuietMarker || strings.TrimSpace(message) == ""
	d.logf("worker note %s: taken %s, turn ended %s %s after placing, quiet=%v, message %d chars", key, time.UnixMilli(taken).Format("15:04:05.000"), end.Outcome, time.Since(started).Round(time.Millisecond), quiet, len(message))
	return message, nil
}

func (d *Daemon) postWorkerAsk(bot protocol.SessionID, askID, subject string) {
	chat, err := d.chatOf(bot)
	if err != nil {
		d.logf("worker ask %s: %v", askID, err)
		return
	}
	spikeWorkers.Lock()
	worker := protocol.SessionID("")
	if a := spikeWorkers.asks[askID]; a != nil {
		worker = a.worker
	}
	spikeWorkers.Unlock()
	if err := chat.Post(context.Background(), bot, workerAskPost+askID+"/"+string(worker), subject); err != nil {
		d.logf("worker ask %s: post: %v", askID, err)
	}
}

func (d *Daemon) workerAskOf(caller protocol.SessionID, askID string) (*workerAsk, store.Ask, error) {
	askID = strings.TrimSpace(askID)
	spikeWorkers.Lock()
	a := spikeWorkers.asks[askID]
	spikeWorkers.Unlock()
	if a != nil && a.bot == caller {
		stored, err := d.store.GetOpenAsk(askID)
		if err != nil {
			return nil, store.Ask{}, fmt.Errorf("%s is no longer open", askID)
		}
		return a, stored, nil
	}
	shown, reach, err := d.reachableOpenAsk(caller, askID)
	if err != nil {
		return nil, store.Ask{}, err
	}
	if reach != askOverseen {
		return nil, store.Ask{}, command.Usage("%s is your own ask; only an ask of an agent you oversee can be answered or passed", askID)
	}
	if a == nil {
		a = &workerAsk{bot: caller, worker: shown.stored.SessionID, subject: shown.stored.Subject, opened: time.Now()}
		if worker := d.store.Get(shown.stored.SessionID); worker != nil {
			a.title = d.workerTitle(worker)
		}
	}
	return a, shown.stored, nil
}

func (d *Daemon) runAskAnswer(_ context.Context, c command.Caller, args command.AskAnswerArgs) (any, error) {
	a, stored, err := d.workerAskOf(c.Session, args.Ask)
	if err != nil {
		return nil, err
	}
	shown, err := d.readAsk(stored)
	if err != nil {
		return nil, err
	}
	questions := ask.Questions(shown.wire.Parts)
	if len(questions) == 0 {
		return nil, command.Usage("%s asks no question", stored.ID)
	}
	answer := protocol.AskAnswer{Key: questions[0].Key, Picked: []string{}}
	choice, text := strings.TrimSpace(args.Choice), strings.TrimSpace(args.Text)
	switch {
	case choice != "":
		answer.Picked = []string{choice}
	case text != "" && len(questions[0].Choices) == 0:
		answer.Text = protocol.Ptr(text)
		text = ""
	case text != "":
		answer.Other = protocol.Ptr(text)
		text = ""
	default:
		return nil, command.Usage("pick a choice with {choice} or write the answer in {text}")
	}
	msg := &protocol.AskAnswerMessage{Cmd: protocol.CmdAskAnswer, AskID: stored.ID, Answers: []protocol.AskAnswer{answer}}
	if text != "" {
		msg.Note = protocol.Ptr(text)
	}
	profileID := d.store.Get(c.Session).ProfileID
	by := d.partyView(d.partyOfSession(c.Session)).Name
	if err := d.commitAnswerBy(profileID, stored, shown.wire, msg, stored.To, by); err != nil {
		return nil, err
	}
	d.kickInboxAfterCommit(stored.To)
	d.announceCommitted()
	if holder := d.inboxHolder(stored.To); holder != nil && holder.State != protocol.SessionStatePendingApproval {
		d.handBackTurn(holder.ID)
	}
	spikeWorkers.Lock()
	delete(spikeWorkers.asks, stored.ID)
	spikeWorkers.Unlock()
	d.logf("worker ask %s: answered by the bot %s after the ask opened", stored.ID, time.Since(a.opened).Round(time.Millisecond))
	return &protocol.AskCloseResult{ID: stored.ID}, nil
}

func (d *Daemon) runAskPass(_ context.Context, c command.Caller, args command.AskPassArgs) (any, error) {
	a, stored, err := d.workerAskOf(c.Session, args.Ask)
	if err != nil {
		return nil, err
	}
	spikeWorkers.Lock()
	a.passed = true
	spikeWorkers.asks[stored.ID] = a
	inTurn := a.inTurn
	spikeWorkers.Unlock()
	d.projectAsks()
	if !inTurn {
		d.postWorkerAsk(c.Session, stored.ID, stored.Subject)
	}
	d.logf("worker ask %s: passed to the user %s after the ask opened", stored.ID, time.Since(a.opened).Round(time.Millisecond))
	return &protocol.AskCloseResult{ID: stored.ID}, nil
}

func (d *Daemon) workerAskAnswered(askID string, msg *protocol.AskAnswerMessage) {
	spikeWorkers.Lock()
	a := spikeWorkers.asks[askID]
	delete(spikeWorkers.asks, askID)
	spikeWorkers.Unlock()
	if a == nil || !a.passed {
		return
	}
	var picked []string
	for _, answer := range msg.Answers {
		picked = append(picked, answer.Picked...)
		if text := protocol.Deref(answer.Text); text != "" {
			picked = append(picked, text)
		}
		if other := protocol.Deref(answer.Other); other != "" {
			picked = append(picked, other)
		}
	}
	d.setPost(a.bot, "post/"+workerAskPost+askID+"/"+string(a.worker), a.subject+"\n\npicked · "+strings.Join(picked, ", "))
	text := fmt.Sprintf("The user answered your worker %q's question %q in this chat: %s. The worker has the answer and goes on with it.", a.title, a.subject, strings.Join(picked, "; "))
	chat, err := d.chatOf(a.bot)
	if err != nil {
		d.logf("worker ask %s: %v", askID, err)
		return
	}
	if err := chat.Post(context.Background(), a.bot, workerAnswerPost+askID, text); err != nil {
		d.logf("worker ask %s: post answer: %v", askID, err)
	}
	d.logf("worker ask %s: the user answered %s after the ask opened", askID, time.Since(a.opened).Round(time.Millisecond))
}

func (d *Daemon) workerStateChanged(sessionID protocol.SessionID) {
	if !d.speaksForWorkers() {
		return
	}
	worker := d.store.Get(sessionID)
	if worker == nil {
		return
	}
	bot := d.workerBot(worker)
	if bot == "" || worker.Kind == protocol.SessionKindChat {
		return
	}
	stopped := worker.State == protocol.SessionStatePendingApproval
	if _, placed, err := d.store.SessionPlacement(sessionID); err == nil && placed {
		stopped = false
	}
	spikeWorkers.Lock()
	was := spikeWorkers.stopped[sessionID]
	spikeWorkers.stopped[sessionID] = stopped
	spikeWorkers.stops++
	n := spikeWorkers.stops
	spikeWorkers.Unlock()
	if !stopped || was {
		return
	}
	title := d.workerTitle(worker)
	d.life.Go("workerStopNote", func() {
		screen := ""
		if peek := d.agentPeekScreen(worker); peek != nil {
			screen = lastLines(peek.Text, 16)
		}
		key := fmt.Sprintf("stop/%s/%d", sessionID, n)
		if _, err := d.tellBotAboutWorker(d.life.Context(), bot, key, workerStopNote(title, worker.Agent, screen)); err != nil {
			d.logf("worker stop %s: %v", sessionID, err)
		}
		chat, err := d.chatOf(bot)
		if err != nil {
			return
		}
		if err := chat.Post(context.Background(), bot, fmt.Sprintf("%s%s/%d", workerStopPost, sessionID, n), "Open worker"); err != nil {
			d.logf("worker stop %s: post: %v", sessionID, err)
		}
	})
}

func lastLines(text string, n int) string {
	var kept []string
	for _, line := range strings.Split(text, "\n") {
		if strings.TrimSpace(line) != "" {
			kept = append(kept, strings.TrimRight(line, " "))
		}
	}
	if len(kept) > n {
		kept = kept[len(kept)-n:]
	}
	return strings.Join(kept, "\n")
}

func workerStopNote(title, agent, screen string) string {
	var b strings.Builder
	fmt.Fprintf(&b, "From your worker %q.\n\n", title)
	fmt.Fprintf(&b, "This is not the user's message, and the user has not seen it. Your worker %q is stopped at a question from its own program (%s), and cannot go on until someone answers it in the worker's own window.", title, agent)
	if screen != "" {
		b.WriteString(" Its screen shows:\n\n<worker-screen>\n" + screen + "\n</worker-screen>")
	}
	b.WriteString("\n\nOnly the user can answer it: do not try to answer it yourself. Write the user a short message in your own words: which worker is stopped and what its program asks. An \"Open worker\" button shows under your message; it opens the worker beside this chat, where the user answers.")
	return b.String()
}

func (d *Daemon) workerAboutToHarvest(c command.Caller) func(reason string) {
	worker := d.sessionForBroadcast(d.store.Get(c.Session))
	bot := d.workerBot(worker)
	if bot == "" || protocol.Deref(worker.SeedID) == "" {
		return nil
	}
	seedID := protocol.Deref(worker.SeedID)
	title := d.workerTitle(worker)
	return func(reason string) {
		first, _, _ := strings.Cut(strings.TrimSpace(reason), "\n")
		d.markWorkerCardDone(bot, worker, first)
		note := workerDoneNote(title, reason)
		d.life.Go("workerDoneNote", func() {
			if _, err := d.tellBotAboutWorker(d.life.Context(), bot, "done/"+seedID, note); err != nil {
				d.logf("worker done %s: %v", seedID, err)
			}
		})
	}
}

func (d *Daemon) markWorkerCardDone(bot protocol.SessionID, worker *protocol.Session, line string) {
	d.editPost(bot, "post/"+workerCardPrefix+string(worker.ID), func(text string) string {
		said, _, _ := strings.Cut(text, "\n\ndone · ")
		return said + "\n\ndone · " + line
	})
}

func (d *Daemon) setPost(bot protocol.SessionID, id, text string) {
	d.editPost(bot, id, func(string) string { return text })
}

func (d *Daemon) editPost(bot protocol.SessionID, id string, change func(string) string) {
	log, err := d.chatLog()
	if err != nil {
		return
	}
	ctx := context.Background()
	chat := log.Chat(string(bot))
	var card *chatlog.Assistant
	for before := int64(0); card == nil; {
		page, err := chat.Page(ctx, before, 200)
		if err != nil || len(page.Entries) == 0 {
			break
		}
		for _, entry := range page.Entries {
			if a, ok := entry.Data.(chatlog.Assistant); ok && entry.ID == id {
				card = &a
			}
		}
		before = page.Entries[0].Seq
	}
	if card == nil {
		d.logf("edit post: no %s in %s", id, bot)
		return
	}
	card.Text = change(card.Text)
	if _, err := chat.Commit(ctx, chatlog.Batch{Entries: []chatlog.Change{chatlog.Set{ID: id, Data: *card}}}); err != nil {
		d.logf("edit post %s: %v", id, err)
	}
}

func workerDoneNote(title, reason string) string {
	var b strings.Builder
	fmt.Fprintf(&b, "From your worker %q.\n\n", title)
	fmt.Fprintf(&b, "This is not the user's message, and the user has not seen it. Your worker %q finished. Its closing note:\n\n<worker-result>\n%s\n</worker-result>\n\n", title, strings.TrimSpace(reason))
	b.WriteString("The worker's card in this chat already shows the user that it is done, with the first line of that note. Do not report this worker on its own. Write to the user only when this result completes the piece of work the user asked you for (then tell them how the whole piece of work went, once), or when it changes something you told them. Otherwise reply exactly " + workerQuietMarker + " and nothing else, so the user sees nothing.")
	return b.String()
}
