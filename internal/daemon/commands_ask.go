package daemon

import (
	"bufio"
	"bytes"
	"context"
	"encoding/base64"
	"encoding/json"
	"errors"
	"fmt"
	"os"
	"strings"

	"github.com/victorarias/attn/internal/ask"
	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/protocol"
)

func (d *Daemon) askCommands() map[string]command.Handler {
	return map[string]command.Handler{
		"ask": command.Typed(func(ctx context.Context, c command.Caller, a command.AskArgs) (any, error) {
			return d.runAsk(ctx, c, a, refuseWithoutQuestions)
		}),
		"tell": command.Typed(func(ctx context.Context, c command.Caller, a command.TellArgs) (any, error) {
			return d.runAsk(ctx, c, command.AskArgs(a), refuseQuestions)
		}),
		"ask list": command.Typed(func(_ context.Context, c command.Caller, _ command.AskListArgs) (any, error) {
			if c.Principal == command.PrincipalClient {
				return d.askListForProfile(c.Profile)
			}
			return d.askList(c.Session)
		}),
		"ask show": command.Typed(func(_ context.Context, c command.Caller, a command.AskShowArgs) (any, error) {
			if c.Principal == command.PrincipalClient {
				return d.askShowForProfile(c.Profile, a.Ask)
			}
			return d.askShow(c.Session, a.Ask)
		}),
		"ask amend":  command.Typed(d.runAskAmend),
		"ask answer": command.Typed(d.runAskAnswer),
		"ask close": command.Typed(func(_ context.Context, c command.Caller, a command.AskCloseArgs) (any, error) {
			if c.Principal == command.PrincipalClient {
				return d.askCloseForProfile(c.Profile, a.Ask, a.Reason, d.callerActor(c))
			}
			return d.askClose(c.Session, a.Ask, a.Reason)
		}),
	}
}

func refuseWithoutQuestions(parts []protocol.AskPart) error {
	if ask.AwaitsAnswer(parts) {
		return nil
	}
	return command.Usage("this ask has no question block, so the user cannot tell what you need. If you need notes or an answer, add a `:::question-text` block. If you only want to inform them, use `{attn tell}`")
}

func refuseQuestions(parts []protocol.AskPart) error {
	if !ask.AwaitsAnswer(parts) {
		return nil
	}
	return command.Usage("this holds a question block, and the user can dismiss what you tell them without an answer. To ask them something, use `{attn ask}`")
}

func (d *Daemon) runAskAnswer(_ context.Context, c command.Caller, a command.AskAnswerArgs) (any, error) {
	if c.Principal != command.PrincipalClient {
		return nil, command.Refuse("not_allowed", "only external clients answer asks with a command; the user answers in the app")
	}
	askID := strings.TrimSpace(a.Ask)
	if askID == "" {
		return nil, command.Usage("{ask} is required")
	}
	answers := []protocol.AskAnswer{}
	if trimmed := bytes.TrimSpace(a.Answers); len(trimmed) > 0 && string(trimmed) != "null" {
		if err := json.Unmarshal(trimmed, &answers); err != nil {
			return nil, command.Usage("{answers}: %v", err)
		}
		if answers == nil {
			answers = []protocol.AskAnswer{}
		}
	}
	msg := &protocol.AskAnswerMessage{AskID: askID, Answers: answers}
	if strings.TrimSpace(a.Note) != "" {
		msg.Note = protocol.Ptr(a.Note)
	}
	if a.ToChief {
		msg.ToChief = protocol.Ptr(true)
	}
	if err := d.answerAsk(msg, c.Profile, d.callerActor(c)); err != nil {
		if errors.Is(err, errAskGone) {
			return nil, command.Refuse("ask_not_open", "%s", err.Error())
		}
		var validation askValidationError
		if errors.As(err, &validation) {
			return nil, command.Usage("%s", validation.Error())
		}
		return nil, err
	}
	return protocol.AskAnswerCommandResult{ID: askID}, nil
}

func (d *Daemon) runAsk(ctx context.Context, c command.Caller, a command.AskArgs, refuse func([]protocol.AskPart) error) (any, error) {
	if strings.TrimSpace(a.Markdown) == "" {
		return nil, command.Usage("there is no markdown; write it in {markdown}")
	}
	baseDir, err := d.askBaseDir(c, a.BaseDir)
	if err != nil {
		return nil, err
	}
	parts, err := ask.Parse(a.Markdown, d.clock.Wall())
	if err != nil {
		return nil, err
	}
	if err := refuse(parts); err != nil {
		return nil, err
	}
	paths, err := ask.ShownImages(a.Subject, parts, baseDir)
	if err != nil {
		return nil, err
	}
	images, err := readAskImages(paths)
	if err != nil {
		return nil, err
	}
	msg := protocol.AskOpenMessage{Cmd: protocol.CmdAskOpen, SessionID: c.Session, Markdown: a.Markdown, BaseDir: baseDir, Images: images}
	if seed := strings.TrimSpace(a.Seed); seed != "" {
		msg.SeedID = protocol.Ptr(seed)
	}
	if re := strings.TrimSpace(a.Re); re != "" {
		msg.Re = protocol.Ptr(re)
	}
	if subject := strings.TrimSpace(a.Subject); subject != "" {
		msg.Subject = protocol.Ptr(subject)
	}
	if d.home.Active() {
		return d.askOpen(&msg)
	}
	if idle := d.home.IdleReason(); idle != "" {
		return nil, protocol.Refuse(protocol.RefusalWrongState, "%s", idle)
	}
	return d.askOnHome(ctx, msg, msg.SessionID, func(reply protocol.Response) *protocol.Ask { return reply.AskOpenResult })
}

func (d *Daemon) runAskAmend(ctx context.Context, c command.Caller, a command.AskAmendArgs) (any, error) {
	if strings.TrimSpace(a.Markdown) == "" {
		return nil, command.Usage("the amendment has no markdown; write it in {markdown}")
	}
	baseDir, err := d.askBaseDir(c, a.BaseDir)
	if err != nil {
		return nil, err
	}
	parts, err := ask.Parse(a.Markdown, d.clock.Wall())
	if err != nil {
		return nil, err
	}
	paths, err := ask.ShownImages("", parts, baseDir)
	if err != nil {
		return nil, err
	}
	images, err := readAskImages(paths)
	if err != nil {
		return nil, err
	}
	msg := protocol.AskAmendMessage{Cmd: protocol.CmdAskAmend, SessionID: c.Session, AskID: strings.TrimSpace(a.Ask), Markdown: a.Markdown, BaseDir: baseDir, Images: images}
	if d.home.Active() {
		return d.askAmend(&msg)
	}
	if idle := d.home.IdleReason(); idle != "" {
		return nil, protocol.Refuse(protocol.RefusalWrongState, "%s", idle)
	}
	return d.askOnHome(ctx, msg, msg.SessionID, func(reply protocol.Response) *protocol.Ask { return reply.AskAmendResult })
}

func (d *Daemon) askBaseDir(c command.Caller, given string) (string, error) {
	if given != "" {
		return given, nil
	}
	if c.Session != "" {
		scope := c.Profile
		if scope == "" {
			scope, _ = d.store.SessionProfileID(c.Session)
		}
		if row := d.profileStore(scope).GetSession(c.Session); row != nil && row.Directory != "" {
			return row.Directory, nil
		}
	}
	return "", errors.New("this caller has no session folder to resolve the ask's images against; name each image by its absolute path")
}

func readAskImages(paths []string) ([]protocol.AskImage, error) {
	total := int64(0)
	for _, path := range paths {
		info, err := os.Stat(path)
		if err != nil {
			return nil, fmt.Errorf("the ask shows the image %s, which cannot be read: %w", path, errors.Unwrap(err))
		}
		if !info.Mode().IsRegular() {
			return nil, fmt.Errorf("the ask shows the image %s, which is not a file", path)
		}
		total += info.Size()
	}
	if total > ask.MaxImageBytes {
		return nil, fmt.Errorf("an ask's images are copied with it and hold at most max_ask_image_bytes=%d (%d MiB) together; these %d images hold %d bytes. Show fewer or smaller images",
			ask.MaxImageBytes, ask.MaxImageBytes>>20, len(paths), total)
	}
	images := make([]protocol.AskImage, 0, len(paths))
	for _, path := range paths {
		data, err := os.ReadFile(path)
		if err != nil {
			return nil, fmt.Errorf("the ask shows the image %s, which cannot be read: %w", path, err)
		}
		images = append(images, protocol.AskImage{Path: path, DataBase64: base64.StdEncoding.EncodeToString(data)})
	}
	return images, nil
}

func (d *Daemon) askOnHome(ctx context.Context, msg any, sessionID protocol.SessionID, result func(protocol.Response) *protocol.Ask) (protocol.Ask, error) {
	frame, err := json.Marshal(msg)
	if err != nil {
		return protocol.Ask{}, err
	}
	var out bytes.Buffer
	if err := d.router().Forward(ctx, append(frame, '\n'), forwardRequest{Caller: sessionID}, nil, &out); err != nil {
		return protocol.Ask{}, err
	}
	var reply protocol.Response
	scanner := bufio.NewScanner(&out)
	scanner.Buffer(nil, protocol.MaxSocketFrameBytes)
	for scanner.Scan() {
		reply = protocol.Response{}
		if err := json.Unmarshal(scanner.Bytes(), &reply); err != nil {
			return protocol.Ask{}, fmt.Errorf("the home's reply to the ask: %w", err)
		}
	}
	if refusal := reply.CommandRefusal; refusal != nil && !reply.Ok {
		return protocol.Ask{}, &command.Refusal{Code: refusal.Code, Message: refusal.Message, Fix: protocol.Deref(refusal.Fix)}
	}
	if !reply.Ok || result(reply) == nil {
		return protocol.Ask{}, errors.New(protocol.Deref(reply.Error))
	}
	return *result(reply), nil
}
