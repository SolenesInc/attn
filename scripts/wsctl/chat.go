package main

import (
	"context"
	"encoding/json"
	"errors"
	"flag"
	"fmt"
	"strings"
	"time"

	"github.com/victorarias/attn/internal/protocol"
	"nhooyr.io/websocket"
)

func chat(args []string) error {
	fs := flag.NewFlagSet("chat", flag.ExitOnError)
	session := fs.String("session", "", "the session whose chat to watch (required)")
	id := fs.String("courier", "", "the courier id, kept across runs to resume (default: a new one)")
	resume := fs.Int("resume", 0, "resume the courier from the last message applied, this n")
	count := fs.Int("count", 1, "end after this many chat messages")
	quietFrom := fs.Int("quiet-from", 0, "stop acknowledging from this n on")
	quietFor := fs.Duration("quiet-for", 0, "after a quiet message, acknowledge the newest once this long has passed")
	timeout := fs.Duration("timeout", 60*time.Second, "end after this long")
	fs.Parse(args)
	if *session == "" {
		return errors.New("--session is required")
	}
	if *id == "" {
		*id = newID("wsctl-courier")
	}
	ctx, cancel := context.WithTimeout(context.Background(), *timeout)
	defer cancel()
	conn, _, err := websocket.Dial(ctx, wsURL(), nil)
	if err != nil {
		return fmt.Errorf("dial %s: %w", wsURL(), err)
	}
	conn.SetReadLimit(16 << 20)
	defer conn.Close(websocket.StatusNormalClosure, "")
	if _, err := hello(ctx, conn); err != nil {
		return err
	}
	write := func(v any) error {
		body, err := json.Marshal(v)
		if err != nil {
			return err
		}
		return conn.Write(ctx, websocket.MessageText, body)
	}
	start := protocol.ChatWatchMessage{Cmd: protocol.CmdChatWatch, SessionID: protocol.SessionID(*session), Courier: *id}
	if *resume > 0 {
		start.Resume = resume
	}
	if err := write(start); err != nil {
		return err
	}
	fmt.Printf("courier %s\n", *id)
	frames := make(chan []byte)
	failed := make(chan error, 1)
	go func() {
		for {
			_, data, err := conn.Read(ctx)
			if err != nil {
				failed <- err
				return
			}
			frames <- data
		}
	}()
	tick := time.NewTicker(50 * time.Millisecond)
	defer tick.Stop()
	began := time.Now()
	var quietSince time.Time
	newest, seen := 0, 0
	for seen < *count {
		if !quietSince.IsZero() && *quietFor > 0 && time.Since(quietSince) >= *quietFor {
			fmt.Printf("%7.3fs ack %d after %s quiet\n", time.Since(began).Seconds(), newest, *quietFor)
			if err := write(protocol.CourierAckMessage{Cmd: protocol.CmdCourierAck, Courier: *id, Applied: newest}); err != nil {
				return err
			}
			quietSince = time.Time{}
		}
		var data []byte
		select {
		case data = <-frames:
		case <-tick.C:
			continue
		case err := <-failed:
			if ctx.Err() != nil {
				fmt.Printf("%7.3fs timed out after %d messages; last n=%d\n", time.Since(began).Seconds(), seen, newest)
				return nil
			}
			return fmt.Errorf("read: %w", err)
		}
		var event struct {
			Event   string `json:"event"`
			Courier string `json:"courier"`
		}
		if json.Unmarshal(data, &event) != nil || event.Courier != *id {
			continue
		}
		switch event.Event {
		case protocol.EventCourierEnded:
			var ended protocol.CourierEndedEvent
			_ = json.Unmarshal(data, &ended)
			fmt.Printf("%7.3fs ended: %s\n", time.Since(began).Seconds(), ended.Reason)
			return nil
		case protocol.EventCourier:
			var m protocol.CourierEvent
			if err := json.Unmarshal(data, &m); err != nil {
				return err
			}
			seen++
			newest = m.N
			fmt.Printf("%7.3fs n=%d fresh=%v bytes=%d %s\n", time.Since(began).Seconds(), m.N, protocol.Deref(m.Fresh), len(m.Load), describeTimelineLoad(m.Load))
			if *quietFrom > 0 && m.N >= *quietFrom {
				if quietSince.IsZero() {
					quietSince = time.Now()
				}
				continue
			}
			if err := write(protocol.CourierAckMessage{Cmd: protocol.CmdCourierAck, Courier: *id, Applied: m.N}); err != nil {
				return err
			}
		}
	}
	fmt.Printf("last n=%d\n", newest)
	return nil
}

func describeTimelineLoad(raw json.RawMessage) string {
	var items []struct {
		Tag      string `json:"_tag"`
		Timeline struct {
			Rows  []json.RawMessage `json:"rows"`
			State struct {
				Status string `json:"status"`
			} `json:"state"`
		} `json:"timeline"`
		Ops []json.RawMessage `json:"ops"`
	}
	if json.Unmarshal(raw, &items) != nil {
		return "unreadable load"
	}
	var parts []string
	for _, item := range items {
		switch item.Tag {
		case "timeline":
			parts = append(parts, fmt.Sprintf("timeline rows=%d status=%s", len(item.Timeline.Rows), item.Timeline.State.Status))
		case "change":
			kinds := make([]string, 0, len(item.Ops))
			for _, op := range item.Ops {
				var head []json.RawMessage
				var kind string
				if json.Unmarshal(op, &head) == nil && len(head) > 0 && json.Unmarshal(head[0], &kind) == nil {
					kinds = append(kinds, kind)
				}
			}
			parts = append(parts, "change ops="+strings.Join(kinds, ","))
		default:
			parts = append(parts, item.Tag)
		}
	}
	return strings.Join(parts, "; ")
}
