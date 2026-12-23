package daemon

import (
	"bytes"
	"cmp"
	"encoding/base64"
	"errors"
	"fmt"
	"os"
	"slices"
	"strings"
	"time"

	"github.com/victorarias/attn/internal/ask"
	"github.com/victorarias/attn/internal/cloudlink"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/protocol/homegateway"
)

// homeGatewayImageChunkBytes keeps a chunk's base64 (54,616 bytes) and its fields inside one Home Gateway message.
const homeGatewayImageChunkBytes = 40 << 10

func (d *Daemon) homeGatewaySendAsks(conn *homeGatewayConn) error {
	ids := []string{}
	frames := map[string][]byte{}
	names := d.machineNamesByHost()
	for _, shown := range d.asks() {
		if !askShownIn(conn.phone.ProfileID, shown.profileID) {
			continue
		}
		frame, err := homeGatewayAskFrame(shown.wire, names, conn.api)
		if err != nil {
			return err
		}
		ids = append(ids, shown.wire.ID)
		frames[shown.wire.ID] = frame
	}
	changed := conn.sentAskIDs == nil || !slices.Equal(conn.sentAskIDs, ids)
	for _, id := range ids {
		if bytes.Equal(conn.sentAsks[id], frames[id]) {
			continue
		}
		if err := conn.stream.Send(frames[id]); err != nil {
			return err
		}
		changed = true
	}
	if !changed {
		return nil
	}
	if err := homeGatewaySend(conn, homegateway.HomeGatewayAsks{Event: "asks", Ids: ids}); err != nil {
		return err
	}
	conn.sentAsks, conn.sentAskIDs = frames, ids
	return nil
}

func homeGatewayAskFrame(wire protocol.Ask, machines map[string]string, api int) ([]byte, error) {
	out := homeGatewayAsk(wire, machines, api)
	frame, err := homeGatewayMarshal(homegateway.HomeGatewayAskEvent{Event: "ask", Ask: out})
	if err != nil || len(frame) <= cloudlink.MaxMessageBytes {
		return frame, err
	}
	return homeGatewayMarshal(homegateway.HomeGatewayAskEvent{Event: "ask", Ask: tooLargeAsk(out, len(frame))})
}

// homeGatewayTooLargeSubjectRunes keeps the stand-in for an ask too large for a frame within a few KiB, whatever escaping
// its subject needs.
const homeGatewayTooLargeSubjectRunes = 200

func tooLargeAsk(full homegateway.HomeGatewayAsk, size int) homegateway.HomeGatewayAsk {
	subject := []rune(full.Subject)
	if len(subject) > homeGatewayTooLargeSubjectRunes {
		subject = append(subject[:homeGatewayTooLargeSubjectRunes-1], '…')
	}
	out := homegateway.HomeGatewayAsk{
		ID:            full.ID,
		SessionID:     full.SessionID,
		Subject:       string(subject),
		Parts:         []homegateway.HomeGatewayAskPart{},
		CreatedAt:     full.CreatedAt,
		SeedSlug:      full.SeedSlug,
		CrewMember:    full.CrewMember,
		Stranded:      full.Stranded,
		TooLargeBytes: protocol.Ptr(size),
		MaxFrameBytes: protocol.Ptr(cloudlink.MaxMessageBytes),
	}
	if full.Reply != nil {
		out.Reply = &homegateway.HomeGatewayAskReply{Answers: []homegateway.HomeGatewayAskAnswer{}, AnsweredAt: full.Reply.AnsweredAt, Dismissed: full.Reply.Dismissed}
	}
	return out
}

func homeGatewayAsk(wire protocol.Ask, machines map[string]string, api int) homegateway.HomeGatewayAsk {
	out := homegateway.HomeGatewayAsk{
		ID:         wire.ID,
		SessionID:  string(wire.SessionID),
		Subject:    wire.Subject,
		Parts:      make([]homegateway.HomeGatewayAskPart, 0, len(wire.Parts)),
		CreatedAt:  parseAskTime(wire.CreatedAt),
		SeedSlug:   wire.SeedSlug,
		SeedTitle:  wire.SeedTitle,
		CrewMember: wire.CrewMember,
		Stranded:   wire.Stranded,
	}
	if wire.Re != nil {
		out.Re = &homegateway.HomeGatewayAskThread{AskID: wire.Re.AskID, Subject: wire.Re.Subject, Answer: wire.Re.Answer}
		if wire.Re.AnsweredAt != nil {
			out.Re.AnsweredAt = protocol.Ptr(parseAskTime(*wire.Re.AnsweredAt))
		}
	}
	for _, reference := range wire.References {
		placed := homegateway.HomeGatewayAskFile{Text: reference.Text, Machine: machines[protocol.Deref(reference.Host)], Path: reference.Path}
		switch reference.Kind {
		case protocol.AskReferenceKindFile:
			out.Files = append(out.Files, placed)
		case protocol.AskReferenceKindView:
			out.Files = append(out.Files, placed)
			out.Views = append(out.Views, reference.Text)
		case protocol.AskReferenceKindCommand:
			out.Commands = append(out.Commands, placed)
		}
	}
	runsAt := cmp.Or(protocol.Deref(wire.Cwd), wire.BaseDir)
	out.RunsAt = &homegateway.HomeGatewayAskPlace{Machine: machines[protocol.Deref(wire.Host)], Path: runsAt}
	out.CommandBlocks = homeGatewayAskCommandBlocks(wire, machines)
	for _, part := range wire.Parts {
		out.Parts = append(out.Parts, homegateway.HomeGatewayAskPart{Markdown: part.Markdown, Question: homeGatewayAskQuestion(part.Question, api), AmendedAt: part.AmendedAt})
	}
	if wire.Reply != nil {
		out.Reply = &homegateway.HomeGatewayAskReply{
			Answers:    homeGatewayAskAnswers(wire.Reply.Answers, wire.Reply.Attachments),
			Note:       wire.Reply.Note,
			AnsweredAt: parseAskTime(wire.Reply.AnsweredAt),
			Dismissed:  wire.Reply.Dismissed,
		}
		for _, file := range wire.Reply.Attachments {
			out.Reply.AttachmentNames = append(out.Reply.AttachmentNames, file.Name)
		}
	}
	return out
}

func parseAskTime(value string) time.Time {
	parsed, _ := time.Parse(time.RFC3339Nano, value)
	return parsed.UTC()
}

func homeGatewayAskQuestion(question *protocol.AskQuestion, api int) *homegateway.HomeGatewayAskQuestion {
	if question == nil {
		return nil
	}
	if api < homeGatewayAskConditionalAPI && len(question.When) > 0 {
		return &homegateway.HomeGatewayAskQuestion{
			Key:     question.Key,
			Kind:    homegateway.HomeGatewayAskQuestionKindUnknown,
			Prompt:  question.Prompt,
			Context: question.Context,
			Choices: []homegateway.HomeGatewayAskChoice{},
		}
	}
	out := &homegateway.HomeGatewayAskQuestion{
		Key:         question.Key,
		Kind:        homegateway.HomeGatewayAskQuestionKind(question.Kind),
		Prompt:      question.Prompt,
		Context:     question.Context,
		Choices:     make([]homegateway.HomeGatewayAskChoice, 0, len(question.Choices)),
		Recommended: question.Recommended,
	}
	if question.Default != nil {
		out.Default = &homegateway.HomeGatewayAskDefault{Choice: question.Default.Choice, DueAt: parseAskTime(question.Default.DueAt)}
	}
	for _, choice := range question.Choices {
		out.Choices = append(out.Choices, homegateway.HomeGatewayAskChoice{Label: choice.Label, Description: choice.Description})
	}
	if api >= homeGatewayAskConditionalAPI {
		if len(question.When) > 0 {
			out.When = make([]homegateway.HomeGatewayAskWhen, len(question.When))
			for i, cond := range question.When {
				out.When[i] = homegateway.HomeGatewayAskWhen{
					Key:   cond.Key,
					Op:    homegateway.HomeGatewayAskWhenOp(cond.Op),
					Value: cond.Value,
				}
			}
		}
		if question.Number != nil {
			out.Number = &homegateway.HomeGatewayAskNumberSpec{
				Integer: question.Number.Integer,
				Min:     question.Number.Min,
				Max:     question.Number.Max,
			}
		}
	}
	return out
}

func homeGatewayAskAnswers(answers []protocol.AskAnswer, files []protocol.Attachment) []homegateway.HomeGatewayAskAnswer {
	onQuestion, _ := ask.FilesByQuestion(answers, files)
	out := make([]homegateway.HomeGatewayAskAnswer, 0, len(answers))
	for _, answer := range answers {
		shown := homegateway.HomeGatewayAskAnswer{Key: answer.Key, Picked: answer.Picked, Other: answer.Other, Text: answer.Text, Condition: answer.Condition}
		for _, file := range onQuestion[answer.Key] {
			shown.AttachmentNames = append(shown.AttachmentNames, file.Name)
		}
		out = append(out, shown)
	}
	return out
}

func (d *Daemon) homeGatewayAnswerAsk(conn *homeGatewayConn, command homegateway.HomeGatewayAskAnswerCommand) error {
	answers := make([]protocol.AskAnswer, 0, len(command.Answers))
	for _, answer := range command.Answers {
		taken := protocol.AskAnswer{Key: answer.Key, Picked: answer.Picked, Other: answer.Other, Text: answer.Text, Condition: answer.Condition}
		if seen := answer.Artifact; seen != nil {
			taken.Artifact = &protocol.AskAnswerArtifact{ArtifactID: seen.ArtifactID, Version: seen.Version}
		}
		answers = append(answers, taken)
	}
	seen := make([]protocol.AskAnswerArtifact, len(command.ArtifactsSeen))
	for i, artifact := range command.ArtifactsSeen {
		seen[i] = protocol.AskAnswerArtifact{ArtifactID: artifact.ArtifactID, Version: artifact.Version}
	}
	result := homegateway.HomeGatewayAskAnswerResult{Event: "ask_answer_result", RequestID: command.RequestID, AskID: command.AskID}
	err := d.answerAsk(&protocol.AskAnswerMessage{AskID: command.AskID, Answers: answers, Note: command.Note, ToChief: command.ToChief, ArtifactsSeen: seen}, conn.phone.ProfileID)
	if err != nil {
		d.logf("asks: answer to %s from the phone refused: %v", command.AskID, err)
		result.Error = protocol.Ptr(err.Error())
		if errors.Is(err, errAskGone) {
			result.Gone = protocol.Ptr(true)
		}
	}
	return homeGatewaySend(conn, result)
}

func (d *Daemon) homeGatewayDismissAsk(conn *homeGatewayConn, command homegateway.HomeGatewayAskDismissCommand) error {
	result := homegateway.HomeGatewayAskDismissResult{Event: "ask_dismiss_result", RequestID: command.RequestID, AskID: command.AskID}
	if err := d.dismissAsk(command.AskID, conn.phone.ProfileID); err != nil {
		d.logf("asks: dismissing %s from the phone refused: %v", command.AskID, err)
		result.Error = protocol.Ptr(err.Error())
		if errors.Is(err, errAskGone) {
			result.Gone = protocol.Ptr(true)
		}
	}
	return homeGatewaySend(conn, result)
}

func (d *Daemon) homeGatewayAskSeedMentions(conn *homeGatewayConn, command homegateway.HomeGatewayAskSeedMentions) error {
	result := homegateway.HomeGatewayAskSeedMentionsResult{Event: "ask_seed_mentions_result", RequestID: command.RequestID, Mentions: []homegateway.HomeGatewaySeedMention{}}
	mentions, err := d.askSeedMentions(command.AskID, conn.phone.ProfileID)
	if err != nil {
		result.Error = protocol.Ptr(err.Error())
	} else {
		for _, mention := range mentions {
			result.Mentions = append(result.Mentions, homegateway.HomeGatewaySeedMention{Text: mention.Text, SeedID: mention.SeedID})
		}
	}
	frame, err := homeGatewayMarshal(result)
	if err != nil {
		return err
	}
	if len(frame) > cloudlink.MaxMessageBytes {
		result.Mentions = []homegateway.HomeGatewaySeedMention{}
		result.Error = protocol.Ptr(fmt.Sprintf("Seed mentions need %d bytes; the phone message limit is %d bytes", len(frame), cloudlink.MaxMessageBytes))
		return homeGatewaySend(conn, result)
	}
	return conn.sendRaw(frame)
}

func (d *Daemon) homeGatewayAskImage(conn *homeGatewayConn, command homegateway.HomeGatewayAskImage) error {
	mimeType, file, err := d.homeGatewayAskImageFile(conn, strings.TrimSpace(command.AskID), command.Src)
	var chunk []byte
	var size int
	if err == nil {
		chunk, size, err = homeGatewayImageChunk(file, command.Src, command.Offset)
	}
	if err != nil {
		return homeGatewaySend(conn, homegateway.HomeGatewayAskImageError{Event: "ask_image_error", RequestID: command.RequestID, Message: err.Error()})
	}
	return homeGatewaySend(conn, homegateway.HomeGatewayAskImageChunk{
		Event:      "ask_image_chunk",
		RequestID:  command.RequestID,
		Offset:     command.Offset,
		Size:       size,
		MimeType:   mimeType,
		DataBase64: base64.StdEncoding.EncodeToString(chunk),
	})
}

func homeGatewayImageChunk(file, name string, offset int) (chunk []byte, size int, err error) {
	info, err := os.Stat(file)
	if err != nil {
		return nil, 0, err
	}
	size = int(info.Size())
	if offset < 0 || offset > size {
		return nil, 0, fmt.Errorf("offset %d is outside %s, which holds %d bytes", offset, name, size)
	}
	chunk, err = readFileChunk(file, offset, min(homeGatewayImageChunkBytes, size-offset))
	return chunk, size, err
}

func (d *Daemon) homeGatewayAskImageFile(conn *homeGatewayConn, askID, src string) (mimeType, file string, err error) {
	stored, err := d.askShownTo(askID, conn.phone.ProfileID)
	if err != nil {
		return "", "", err
	}
	imagePath, ok := ask.ResolveImage(stored.BaseDir, src)
	if !ok {
		return "", "", fmt.Errorf("%s is not a local image with one of the extensions an ask shows", src)
	}
	return askImageCopy(stored.ID, imagePath)
}
