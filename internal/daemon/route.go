package daemon

import (
	"bufio"
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"reflect"
	"strings"

	"github.com/victorarias/attn/internal/bridge"
	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/courier"
	"github.com/victorarias/attn/internal/enrollment"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/pty"
	"github.com/victorarias/attn/internal/ptybackend"
	"github.com/victorarias/attn/internal/setting"
)

type machinePart struct {
	readOnly bool
	answers  reflect.Type
	run      func(context.Context, protocol.Placed) (any, error)
	decode   func([]byte) (protocol.Placed, error)
}

type Router struct {
	daemon *Daemon
	here   map[string]machinePart
}

func (d *Daemon) router() *Router {
	d.routerOnce.Do(func() { d.routes = &Router{daemon: d, here: d.machineParts()} })
	return d.routes
}

func Call[R any](ctx context.Context, r *Router, msg protocol.Placed) (R, error) {
	var answer R
	conn, err := r.bridge(msg)
	if err != nil {
		return answer, err
	}
	if conn != nil {
		err = conn.Call(ctx, bridgeCall, msg, &answer)
		return answer, terminalBridgeError(err)
	}
	part, ok := r.here[msg.CommandName()]
	if !ok {
		return answer, fmt.Errorf("no machine part runs %s", msg.CommandName())
	}
	result, err := part.run(ctx, msg)
	if err != nil {
		return answer, err
	}
	answer, ok = result.(R)
	if !ok {
		return answer, fmt.Errorf("%s answers %T, not %T", msg.CommandName(), result, answer)
	}
	return answer, nil
}

func (r *Router) Send(msg protocol.Placed, answered func(error)) {
	release, ok := r.daemon.life.Hold("terminalSend")
	if !ok {
		answered(errDaemonStopping)
		return
	}
	answer := func(err error) {
		defer release()
		answered(err)
	}
	conn, err := r.terminalBridge(protocol.TerminalID(msg.Locate()))
	if err != nil {
		answer(err)
		return
	}
	if conn != nil {
		conn.Send(msg, func(err error) { answer(terminalBridgeError(err)) })
		pausepoint.At(pausepoint.BridgeSendQueued)
		return
	}
	part, ok := r.here[msg.CommandName()]
	if !ok {
		answer(fmt.Errorf("no machine part runs %s", msg.CommandName()))
		return
	}
	_, err = part.run(context.Background(), msg)
	answer(err)
}

type Origin struct {
	Host, Name    string
	Caller        protocol.SessionID
	CallerProfile string
	session       *bridgeSession
}

type originKey struct{}

func OriginOf(ctx context.Context) (Origin, bool) {
	origin, ok := ctx.Value(originKey{}).(Origin)
	return origin, ok
}

func callerHost(ctx context.Context) string {
	if origin, remote := OriginOf(ctx); remote {
		return origin.Host
	}
	return ""
}

func (r *Router) bridge(msg protocol.Placed) (*bridge.Conn, error) {
	d := r.daemon
	var host string
	var home bool
	switch msg.Placement().Locator {
	case protocol.LocatorHome:
		home = true
	case protocol.LocatorSetting:
		spec, err := writableSetting(msg.Locate())
		if err != nil {
			return nil, err
		}
		home = spec.Class == setting.Home
		host, err = settingMachine(d, spec, msg)
		if err != nil {
			return nil, err
		}
	case protocol.LocatorMachine:
		host = d.machineFor(msg.Locate()).Outpost()
	case protocol.LocatorSession:
		place := d.sessionPlace(protocol.SessionID(msg.Locate()))
		host, home = place.Outpost(), !place.Known()
	case protocol.LocatorTerminal:
		place := d.sessionPlace(d.terminals().owner(harness.TerminalID(msg.Locate())))
		host, home = place.Outpost(), !place.Known()
	}
	if home {
		status := d.enrollmentStatus()
		if !status.IsHome() {
			conn, _, err := d.homeConn(status)
			return conn, err
		}
	}
	if host == "" {
		return nil, nil
	}
	conn, _, err := d.outpostConn(host)
	return conn, err
}

func settingMachine(d *Daemon, spec *setting.Setting, msg protocol.Placed) (string, error) {
	set, ok := msg.(protocol.SetSettingMessage)
	if !ok || protocol.Deref(set.Machine) == "" {
		return "", nil
	}
	if spec.Class != setting.Machine {
		return "", fmt.Errorf("%s is a setting of the home, not of one machine; set it without a machine", set.Key)
	}
	return d.machineFor(*set.Machine).Outpost(), nil
}

func (d *Daemon) homeUnreachable(name string) error {
	if notice := d.homeUpdateNoticeText(name); notice != "" {
		return &homeUnreachableError{home: name, message: notice + "; this call did not run"}
	}
	return &homeUnreachableError{home: name, message: name + " is unreachable; this needs it now"}
}

func homeName(status enrollment.Status) string {
	if status.HomeName != "" {
		return status.HomeName
	}
	return status.CopiedFrom()
}

func (d *Daemon) homeConn(status enrollment.Status) (*bridge.Conn, string, error) {
	name := homeName(status)
	if conn := d.homeBridge(); conn != nil {
		return conn, name, nil
	}
	return nil, name, d.homeUnreachable(name)
}

type homeUnreachableError struct{ home, message string }

func (e *homeUnreachableError) Error() string { return e.message }

type homeLostError struct{ home, message string }

func (e *homeLostError) Error() string { return e.message }

func homeForwardRefusal(err error) *command.Refusal {
	var unreachable *homeUnreachableError
	if errors.As(err, &unreachable) {
		return &command.Refusal{Code: "home_unreachable", Message: err.Error(), Fix: "Nothing ran. Make the same call again once " + unreachable.home + " is reachable."}
	}
	var lost *homeLostError
	if errors.As(err, &lost) {
		return &command.Refusal{Code: "home_lost", Message: err.Error(), Fix: "It may have run. Check its effect at " + lost.home + " before making the call again."}
	}
	return command.AsRefusal(err)
}

func (d *Daemon) forwardCommand(ctx context.Context, c command.Caller, name string, args json.RawMessage) (any, *command.Refusal) {
	if c.Principal == command.PrincipalClient {
		return nil, command.Refuse("not_allowed", "external client commands run only on the home daemon and cannot be forwarded")
	}
	msg := protocol.RunCommandMessage{Cmd: protocol.CmdRunCommand, Command: name, Args: args}
	if c.Session != "" {
		msg.SessionID = protocol.Ptr(c.Session)
	}
	if c.Profile != "" {
		msg.ProfileID = protocol.Ptr(c.Profile)
	}
	if c.Terminal != "" {
		msg.CallerID = protocol.Ptr(c.Terminal)
	}
	if c.Directory != "" {
		msg.Directory = protocol.Ptr(c.Directory)
	}
	msg.GitEnvironment = c.GitEnvironment
	if c.OnlyReads {
		msg.OnlyReads = protocol.Ptr(true)
	}
	frame, err := json.Marshal(msg)
	if err != nil {
		return nil, command.AsRefusal(err)
	}
	var out bytes.Buffer
	if err := d.router().Forward(ctx, append(frame, '\n'), forwardRequest{Caller: c.Session}, nil, &out); err != nil {
		return nil, homeForwardRefusal(err)
	}
	var reply protocol.Response
	scanner := bufio.NewScanner(&out)
	scanner.Buffer(nil, protocol.MaxSocketFrameBytes)
	for scanner.Scan() {
		reply = protocol.Response{}
		if err := json.Unmarshal(scanner.Bytes(), &reply); err != nil {
			return nil, command.AsRefusal(fmt.Errorf("the home's reply to %s: %w", name, err))
		}
	}
	switch {
	case reply.Ok && protocol.Deref(reply.CommandShownOnce):
		return command.Then{Result: reply.CommandResult, ShownOnce: true}, nil
	case reply.Ok:
		return reply.CommandResult, nil
	case reply.CommandRefusal != nil:
		return nil, &command.Refusal{Code: reply.CommandRefusal.Code, Message: reply.CommandRefusal.Message, Fix: protocol.Deref(reply.CommandRefusal.Fix)}
	default:
		return nil, &command.Refusal{Code: string(protocol.RefusalUnclassified), Message: protocol.Deref(reply.Error)}
	}
}

func (d *Daemon) sessionHost(id protocol.SessionID) string {
	return d.sessionPlace(id).Outpost()
}

func (d *Daemon) localDirectory(session *protocol.Session) string {
	if session == nil {
		return ""
	}
	dir, ok := d.sessionPlace(session.ID).local(session.Directory)
	if !ok {
		return ""
	}
	return dir
}

func (d *Daemon) outpostSessionFor(host string) (*bridgeSession, string, error) {
	row, err := d.machineByID(host)
	if err != nil {
		return nil, host, err
	}
	r := &d.home.outposts
	r.mu.Lock()
	defer r.mu.Unlock()
	if session, reach := outpostSessionReach(d.enrollmentStatus().IsHome(), r.dialers[row.ID]); reach == protocol.OutpostReachReachable {
		return session, row.Name, nil
	}
	return nil, row.Name, &outpostUnreachableError{message: row.Name + " is unreachable; this needs it now"}
}

func (d *Daemon) outpostConn(host string) (*bridge.Conn, string, error) {
	session, name, err := d.outpostSessionFor(host)
	if err != nil {
		return nil, name, err
	}
	return session.Conn(), name, nil
}

type outpostUnknownError struct{ id string }

func (e *outpostUnknownError) Error() string { return fmt.Sprintf("outpost %q does not exist", e.id) }

type outpostUnreachableError struct{ message string }

func (e *outpostUnreachableError) Error() string { return e.message }

func outpostReach(home bool, run *outpostDial) (*bridge.Conn, protocol.OutpostReach) {
	session, reach := outpostSessionReach(home, run)
	if session == nil {
		return nil, reach
	}
	return session.Conn(), reach
}

func outpostSessionReach(home bool, run *outpostDial) (*bridgeSession, protocol.OutpostReach) {
	if !home || run == nil || run.state == bridge.StateLost || run.state == bridge.StateRefused {
		return nil, protocol.OutpostReachUnreachable
	}
	if run.session == nil {
		if run.state == bridge.StateConnecting {
			return nil, protocol.OutpostReachConnecting
		}
		return nil, protocol.OutpostReachUnreachable
	}
	if !run.session.Active() {
		return nil, protocol.OutpostReachUnreachable
	}
	return run.session, protocol.OutpostReachReachable
}

func (r *Router) terminalBridge(t harness.TerminalID) (*bridge.Conn, error) {
	host := r.daemon.sessionHost(r.daemon.terminals().owner(t))
	if host == "" {
		return nil, nil
	}
	conn, _, err := r.daemon.outpostConn(host)
	return conn, err
}

func (r *Router) Attach(ctx context.Context, t harness.TerminalID, subscriber string, opts ptybackend.AttachOptions) (ptybackend.AttachInfo, ptybackend.Stream, error) {
	conn, err := r.terminalBridge(t)
	if err != nil {
		return ptybackend.AttachInfo{}, nil, err
	}
	if conn != nil {
		info, stream, err := conn.Attach(ctx, bridge.AttachRequest{Terminal: t, Subscriber: subscriber, Options: opts})
		return info, stream, terminalBridgeError(err)
	}
	return r.daemon.ptyBackend.Attach(ctx, t, subscriber, opts)
}

func (r *Router) Courier(msg protocol.ChatWatchMessage, screen courier.Screen) (bridge.CourierHold, error) {
	conn, err := r.bridge(msg)
	if err != nil {
		return nil, err
	}
	if conn != nil {
		stream, err := conn.Courier(r.daemon.life.Context(), bridge.CourierRequest{Session: msg.SessionID, Courier: msg.Courier, Resume: msg.Resume}, screen)
		if _, refused := errors.AsType[*bridge.CallRejected](err); err != nil && !refused {
			return nil, &outpostUnreachableError{message: err.Error()}
		}
		if err != nil {
			return nil, err
		}
		return stream, nil
	}
	return r.daemon.carryCourier(msg.SessionID, msg.Courier, msg.Resume, screen)
}

func runs[M protocol.Placed, R any](parts map[string]machinePart, readOnly bool, run func(context.Context, M) (R, error)) {
	var command M
	parts[command.CommandName()] = machinePart{
		readOnly: readOnly,
		answers:  reflect.TypeFor[R](),
		run: func(ctx context.Context, msg protocol.Placed) (any, error) {
			typed, ok := msg.(M)
			if !ok {
				return nil, fmt.Errorf("%s carries %T, not %T", msg.CommandName(), msg, command)
			}
			return run(ctx, typed)
		},
		decode: func(raw []byte) (protocol.Placed, error) {
			var msg M
			err := json.Unmarshal(raw, &msg)
			return msg, err
		},
	}
}

func terminalBridgeError(err error) error {
	var rejected *bridge.CallRejected
	if errors.As(err, &rejected) && strings.Contains(rejected.Reason, pty.ErrSessionNotFound.Error()) {
		return fmt.Errorf("%w: %v", pty.ErrSessionNotFound, err)
	}
	return err
}
