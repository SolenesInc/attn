package daemon

import (
	"context"
	"encoding/json"
	"fmt"

	"github.com/victorarias/attn/internal/bridge"
	"github.com/victorarias/attn/internal/protocol"
)

const bridgeCall = "call"

func (d *Daemon) callBridgeHandler(order *terminalOrder, slot *bridgeSessionSlot) func(*bridge.Conn, bridge.NewChannel) {
	return func(conn *bridge.Conn, incoming bridge.NewChannel) {
		var header struct {
			Cmd string `json:"cmd"`
		}
		if err := json.Unmarshal(bridge.CallHeader(incoming), &header); err != nil {
			_ = incoming.Reject(bridge.Prohibited, err.Error())
			return
		}
		part, ok := d.router().here[header.Cmd]
		if !ok {
			_ = incoming.Reject(bridge.UnknownChannelType, fmt.Sprintf("no machine part runs %s", header.Cmd))
			return
		}
		msg, err := part.decode(bridge.CallHeader(incoming))
		if err != nil {
			_ = incoming.Reject(bridge.Prohibited, err.Error())
			return
		}
		var session *bridgeSession
		if slot != nil {
			session = slot.Get()
		} else {
			session = d.outpostSession(conn)
		}
		if !session.Active() {
			rejectBridgeChannel(incoming, d.life.Ended())
			return
		}
		host := session.Host()
		execute := func(sessionCtx context.Context) {
			bridge.AnswerContext(sessionCtx, incoming, func(ctx context.Context, raw []byte) (any, error) {
				full, err := part.decode(raw)
				if err != nil {
					return nil, err
				}
				if host != "" {
					if !session.Active() {
						return nil, context.Canceled
					}
					row, err := d.machineByID(host)
					if err != nil {
						return nil, err
					}
					ctx = context.WithValue(ctx, originKey{}, Origin{Host: host, Name: row.Name, session: session})
					return Call[any](ctx, d.router(), full)
				}
				if err := d.awaitRecovered(); err != nil {
					return nil, err
				}
				return part.run(ctx, full)
			})
		}
		if msg.Placement().Locator == protocol.LocatorTerminal && !part.readOnly {
			terminal := protocol.TerminalID(msg.Locate())
			if !order.queue(terminal, func() { execute(session.Context()) }) {
				return
			}
			if !d.life.Go("bridgeTerminalOrder", func() { order.runQueued(terminal) }) {
				order.runQueued(terminal)
			}
		} else if ok, stopping := session.Serve("bridgeTerminal", execute); !ok {
			rejectBridgeChannel(incoming, stopping)
		}
	}
}

func (d *Daemon) inputBridgeHandler(order *terminalOrder) func(*bridge.Conn, bridge.NewChannel) {
	return func(conn *bridge.Conn, incoming bridge.NewChannel) {
		d.serveOutpostChannel(conn, incoming, "bridgeInput", func(ctx context.Context, _ *bridgeSession) {
			bridge.ServeInput(incoming, func(raw json.RawMessage, answer func(error)) {
				var header struct {
					Cmd string `json:"cmd"`
				}
				if err := json.Unmarshal(raw, &header); err != nil {
					answer(err)
					return
				}
				part, ok := d.router().here[header.Cmd]
				if !ok {
					answer(fmt.Errorf("no machine part runs %s", header.Cmd))
					return
				}
				msg, err := part.decode(raw)
				if err != nil {
					answer(err)
					return
				}
				terminal := protocol.TerminalID(msg.Locate())
				if !order.queue(terminal, func() {
					if err := d.awaitRecovered(); err != nil {
						answer(err)
						return
					}
					_, err := part.run(ctx, msg)
					answer(err)
				}) {
					return
				}
				if !d.life.Go("bridgeTerminalOrder", func() { order.runQueued(terminal) }) {
					order.runQueued(terminal)
				}
			})
		})
	}
}

func (d *Daemon) requireSessionHost(id protocol.SessionID) error {
	if host := d.sessionHost(id); host != "" {
		_, _, err := d.outpostConn(host)
		return err
	}
	return nil
}

func (d *Daemon) unreachableSessionHost(id protocol.SessionID) string {
	if host := d.sessionHost(id); host != "" {
		if _, _, err := d.outpostConn(host); err != nil {
			return host
		}
	}
	return ""
}

func (d *Daemon) requireLiveSessionHost(id protocol.SessionID) error {
	if d.sessionLive(context.Background(), id) {
		return d.requireSessionHost(id)
	}
	return nil
}

func (d *Daemon) outpostName(host string) string {
	if row, err := d.machineByID(host); err == nil {
		return row.Name
	}
	return host
}

func (d *Daemon) sendOutpostTheme(ctx context.Context, host string) error {
	theme := d.currentTerminalTheme()
	_, err := Call[struct{}](ctx, d.router(), protocol.TerminalThemeMessage{Cmd: protocol.CmdTerminalTheme, Host: host, Foreground: theme.Foreground, Background: theme.Background, Cursor: theme.Cursor, AnsiPalette: theme.ANSIPalette[:]})
	return err
}
