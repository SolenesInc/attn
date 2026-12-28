package testworld

import (
	"bytes"
	"cmp"
	"encoding/base64"
	"encoding/json"
	"image"
	"image/png"
	"math/rand/v2"
	"testing"

	"github.com/google/uuid"
	"github.com/victorarias/attn/internal/courier"
	"github.com/victorarias/attn/internal/protocol"
)

// The events a Peer records a courier's binary frame and a chat_rows frame as, so Await reads them as it reads JSON
// events: Await[protocol.CourierFrame](p, EventCourierFrame, match).
const (
	EventCourierFrame  = "courier_frame"
	EventChatRowsFrame = "chat_rows_frame"
)

func (p *Peer) recordChatFrame(data []byte) bool {
	var raw []byte
	var event string
	switch data[0] {
	case protocol.BinaryFrameTypeCourier:
		f, err := protocol.DecodeCourierFrame(data)
		if err != nil {
			p.T.Errorf("daemon sent an unreadable courier frame: %v", err)
			return true
		}
		event = EventCourierFrame
		raw, _ = json.Marshal(struct {
			Event string `json:"event"`
			protocol.CourierFrame
		}{event, f})
	case protocol.BinaryFrameTypeChatRows:
		f, err := protocol.DecodeChatRowsFrame(data)
		if err != nil {
			p.T.Errorf("daemon sent an unreadable chat rows frame: %v", err)
			return true
		}
		event = EventChatRowsFrame
		raw, _ = json.Marshal(struct {
			Event string `json:"event"`
			protocol.ChatRowsFrame
		}{event, f})
	default:
		return false
	}
	p.frames = append(p.frames, frame{event: event, raw: raw})
	return true
}

// Refusal is why a chat did not do what an app asked, and nothing when it did.
func Refusal(r protocol.ChatResultMessage) string {
	if r.Failure == nil {
		return ""
	}
	return cmp.Or(protocol.Deref(r.Failure.Details), r.Failure.Text)
}

// ChatRows sends a chat_rows read, with a request id of its own when msg has none, and awaits its answer: the page
// inflated, or why the read failed.
func ChatRows(p *Peer, msg protocol.ChatRowsMessage) (page json.RawMessage, failure string) {
	p.T.Helper()
	msg.Cmd = protocol.CmdChatRows
	if msg.RequestID == nil {
		msg.RequestID = protocol.Ptr(uuid.NewString())
	}
	return ChatPage(p, *msg.RequestID, msg)
}

// ChatPage sends a read of a chat that a chat_rows frame answers, and awaits the page as ChatRows does.
func ChatPage(p *Peer, request string, msg any) (page json.RawMessage, failure string) {
	p.T.Helper()
	p.Send(msg)
	p.take("the page that answers "+request, func(f frame) (bool, error) {
		switch f.event {
		case EventChatRowsFrame:
			var rows protocol.ChatRowsFrame
			if err := json.Unmarshal(f.raw, &rows); err != nil || rows.RequestID != request {
				return false, err
			}
			inflated, err := courier.Inflate(rows.Page)
			page = inflated
			return true, err
		case protocol.EventChatRowsResult:
			var result protocol.ChatRowsResultMessage
			if err := json.Unmarshal(f.raw, &result); err != nil || protocol.Deref(result.RequestID) != request {
				return false, err
			}
			failure = result.Error
			return true, nil
		}
		return false, nil
	})
	return page, failure
}

// NoisePNG is a PNG of random pixels, so it takes about 3 bytes a pixel however it is compressed.
func NoisePNG(t testing.TB, seed uint64, width, height int) []byte {
	t.Helper()
	random := rand.New(rand.NewPCG(seed, seed))
	picture := image.NewRGBA(image.Rect(0, 0, width, height))
	for i := range picture.Pix {
		picture.Pix[i] = byte(random.Uint32())
	}
	for alpha := 3; alpha < len(picture.Pix); alpha += 4 {
		picture.Pix[alpha] = 0xff
	}
	var encoded bytes.Buffer
	if err := png.Encode(&encoded, picture); err != nil {
		t.Fatal(err)
	}
	return encoded.Bytes()
}

// Incompressible is n bytes of text that deflate packs to about three quarters of its size, for a load that must
// reach a courier's send-ahead budget, which counts deflated bytes.
func Incompressible(seed uint64, n int) string {
	random := rand.New(rand.NewPCG(seed, seed))
	raw := make([]byte, n*3/4)
	for i := range raw {
		raw[i] = byte(random.Uint32())
	}
	return base64.StdEncoding.EncodeToString(raw)
}
