package daemon_test

import (
	"bytes"
	"encoding/base64"
	"image"
	"image/color"
	"image/color/palette"
	"image/gif"
	"image/jpeg"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/google/uuid"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/protocol/homegateway"
	"github.com/victorarias/attn/internal/testworld"
)

func (p *testPhone) putAttachmentChunk(owner homegateway.HomeGatewayAttachmentOwner, id, name string, offset int, data []byte, isLast bool) homegateway.HomeGatewayAttachmentPutResult {
	p.t.Helper()
	request := uuid.NewString()
	p.send(homegateway.HomeGatewayAttachmentPut{
		Cmd: "attachment_put", RequestID: request, Owner: owner, AttachmentID: id, Name: name,
		Offset: offset, DataBase64: base64.StdEncoding.EncodeToString(data), IsLast: isLast,
	})
	var result homegateway.HomeGatewayAttachmentPutResult
	p.answered(request, []string{"attachment_put_result"}, &result)
	return result
}

func (p *testPhone) putAttachment(owner homegateway.HomeGatewayAttachmentOwner, name string, data []byte) (string, homegateway.HomeGatewayAttachmentPutResult) {
	p.t.Helper()
	id := uuid.NewString()
	result := p.putAttachmentChunk(owner, id, name, 0, data, true)
	if result.Error != nil || result.NextOffset != len(data) {
		p.t.Fatalf("upload %s = %+v (error %q), want %d bytes taken", name, result, protocol.Deref(result.Error), len(data))
	}
	return id, result
}

func (p *testPhone) discardAttachment(id string) homegateway.HomeGatewayAttachmentDiscardResult {
	p.t.Helper()
	request := uuid.NewString()
	p.send(homegateway.HomeGatewayAttachmentDiscard{Cmd: "attachment_discard", RequestID: request, AttachmentID: id})
	var result homegateway.HomeGatewayAttachmentDiscardResult
	p.answered(request, []string{"attachment_discard_result"}, &result)
	return result
}

func (p *testPhone) bringChatFile(session, id string) homegateway.HomeGatewayChatFileBringResult {
	p.t.Helper()
	request := uuid.NewString()
	p.send(homegateway.HomeGatewayChatFileBring{Cmd: "chat_file_bring", RequestID: request, SessionID: session, AttachmentID: id})
	var result homegateway.HomeGatewayChatFileBringResult
	p.answered(request, []string{"chat_file_bring_result"}, &result)
	return result
}

func sampleJPEG(t *testing.T, width, height int) []byte {
	t.Helper()
	img := image.NewRGBA(image.Rect(0, 0, width, height))
	for y := range height {
		for x := range width {
			img.SetRGBA(x, y, color.RGBA{R: uint8((x * 7) % 256), G: uint8((y * 11) % 256), B: 140, A: 255})
		}
	}
	var out bytes.Buffer
	if err := jpeg.Encode(&out, img, &jpeg.Options{Quality: 85}); err != nil {
		t.Fatal(err)
	}
	return out.Bytes()
}

func exifPortraitJPEGOverOneMiB(t *testing.T) []byte {
	t.Helper()
	const codedW, codedH = 80, 60
	img := image.NewRGBA(image.Rect(0, 0, codedW, codedH))
	for y := range codedH {
		for x := range codedW {
			c := color.RGBA{R: 20, G: 40, B: 230, A: 255}
			if x < codedW/2 {
				c = color.RGBA{R: 230, G: 30, B: 30, A: 255}
			}
			img.SetRGBA(x, y, c)
		}
	}
	var raw bytes.Buffer
	if err := jpeg.Encode(&raw, img, &jpeg.Options{Quality: 90}); err != nil {
		t.Fatal(err)
	}
	src := raw.Bytes()
	if len(src) < 2 || src[0] != 0xFF || src[1] != 0xD8 {
		t.Fatalf("unexpected JPEG header")
	}
	exif := []byte{
		0xFF, 0xE1, 0x00, 0x22,
		'E', 'x', 'i', 'f', 0x00, 0x00,
		'M', 'M', 0x00, 0x2A, 0x00, 0x00, 0x00, 0x08,
		0x00, 0x01,
		0x01, 0x12, 0x00, 0x03, 0x00, 0x00, 0x00, 0x01, 0x00, 0x06, 0x00, 0x00,
		0x00, 0x00, 0x00, 0x00,
	}
	var out bytes.Buffer
	out.Write(src[:2])
	out.Write(exif)
	padChunk := make([]byte, 65002)
	padChunk[0], padChunk[1], padChunk[2], padChunk[3] = 0xFF, 0xFE, 0xFD, 0xE8
	for range 18 {
		out.Write(padChunk)
	}
	out.Write(src[2:])
	return out.Bytes()
}

func sampleGIF(t *testing.T, width, height int) []byte {
	t.Helper()
	img := image.NewPaletted(image.Rect(0, 0, width, height), palette.Plan9)
	for y := range height {
		for x := range width {
			img.SetColorIndex(x, y, uint8((x+y)%len(palette.Plan9)))
		}
	}
	var out bytes.Buffer
	if err := gif.Encode(&out, img, nil); err != nil {
		t.Fatal(err)
	}
	return out.Bytes()
}

var minimalLosslessWebP = []byte("RIFF\x1a\x00\x00\x00WEBPVP8L\x0d\x00\x00\x00\x2f\x00\x00\x00\x10\x07\x10\x11\x11\x88\x88\xfe\x07\x00")

func attachmentFilesOnDisk(t *testing.T, dir, id string) []string {
	t.Helper()
	found, err := filepath.Glob(filepath.Join(dir, "attachments", "*", id+"*"))
	if err != nil {
		t.Fatal(err)
	}
	return found
}

func TestAPhoneUploadsChatPicturesAndFilesResumingAfterDisconnects(t *testing.T) {
	fake := acpChatFake(fakeagent.Codex)
	w := newWorld(t, fake.harness)
	app := w.TrustedApp()
	setSetting(t, app, "phone_access_enabled", "true")
	session := fake.idle(t, w, app)
	phone, _ := welcomedPhone(t, w, app.SelectedProfile())

	chatOwner := homegateway.HomeGatewayAttachmentOwner{Kind: homegateway.HomeGatewayAttachmentOwnerKindChat, ID: session}
	jpegBytes := sampleJPEG(t, 80, 60)
	jpegID := uuid.NewString()
	half := len(jpegBytes) / 2

	if first := phone.putAttachmentChunk(chatOwner, jpegID, "photo.jpg", 0, jpegBytes[:half], false); first.Error != nil || first.NextOffset != half || first.Bytes != nil {
		t.Fatalf("first JPEG chunk = %+v (error %q), want %d bytes staged", first, protocol.Deref(first.Error), half)
	}
	if gap := phone.putAttachmentChunk(chatOwner, jpegID, "photo.jpg", half+1, jpegBytes[half+1:], true); gap.Error == nil {
		t.Fatalf("gap chunk accepted: %+v", gap)
	}
	phone.leave()
	phone = phone.back()
	if resumed := phone.putAttachmentChunk(chatOwner, jpegID, "photo.jpg", 0, jpegBytes[:half], false); resumed.Error != nil || resumed.NextOffset != half || resumed.Bytes != nil {
		t.Fatalf("replayed first chunk after reconnect = %+v (error %q)", resumed, protocol.Deref(resumed.Error))
	}
	last := phone.putAttachmentChunk(chatOwner, jpegID, "photo.jpg", half, jpegBytes[half:], true)
	if last.Error != nil || last.NextOffset != len(jpegBytes) || protocol.Deref(last.Bytes) != len(jpegBytes) ||
		protocol.Deref(last.MediaType) != "image/jpeg" || protocol.Deref(last.Width) != 80 || protocol.Deref(last.Height) != 60 {
		t.Fatalf("final JPEG chunk = %+v (error %q), want image/jpeg 80x60 (%d bytes)", last, protocol.Deref(last.Error), len(jpegBytes))
	}

	phone.leave()
	phone = phone.back()
	replayFromZero := phone.putAttachmentChunk(chatOwner, jpegID, "photo.jpg", 0, jpegBytes[:half], false)
	if replayFromZero.Error != nil || replayFromZero.NextOffset != len(jpegBytes) || protocol.Deref(replayFromZero.Bytes) != len(jpegBytes) ||
		protocol.Deref(replayFromZero.MediaType) != "image/jpeg" || protocol.Deref(replayFromZero.Width) != 80 || protocol.Deref(replayFromZero.Height) != 60 {
		t.Fatalf("replay from byte 0 after finalize = %+v (error %q), want finalized image/jpeg 80x60", replayFromZero, protocol.Deref(replayFromZero.Error))
	}
	replayLast := phone.putAttachmentChunk(chatOwner, jpegID, "photo.jpg", half, jpegBytes[half:], true)
	if replayLast.Error != nil || replayLast.NextOffset != len(jpegBytes) || protocol.Deref(replayLast.Width) != 80 || protocol.Deref(replayLast.Height) != 60 {
		t.Fatalf("replay final chunk after finalize = %+v (error %q)", replayLast, protocol.Deref(replayLast.Error))
	}

	pngBytes := testworld.NoisePNG(t, 1, 40, 30)
	pngID, pngResult := phone.putAttachment(chatOwner, "screen.png", pngBytes)
	if protocol.Deref(pngResult.MediaType) != "image/png" || protocol.Deref(pngResult.Width) != 40 || protocol.Deref(pngResult.Height) != 30 {
		t.Fatalf("PNG upload = %+v, want image/png 40x30", pngResult)
	}

	gifBytes := sampleGIF(t, 32, 24)
	gifID, gifResult := phone.putAttachment(chatOwner, "anim.gif", gifBytes)
	if protocol.Deref(gifResult.MediaType) != "image/gif" || protocol.Deref(gifResult.Width) != 32 || protocol.Deref(gifResult.Height) != 24 {
		t.Fatalf("GIF upload = %+v, want image/gif 32x24", gifResult)
	}
	if mimeType, data, refusal := phone.picture(session, gifID); mimeType != "image/gif" || !bytes.Equal(data, gifBytes) {
		t.Fatalf("GIF readback = %q %d bytes (%s), want original GIF", mimeType, len(data), refusal)
	}

	webpID, webpResult := phone.putAttachment(chatOwner, "clip.webp", minimalLosslessWebP)
	if protocol.Deref(webpResult.MediaType) != "image/webp" || protocol.Deref(webpResult.Width) != 1 || protocol.Deref(webpResult.Height) != 1 {
		t.Fatalf("WebP upload = %+v, want image/webp 1x1", webpResult)
	}
	if mimeType, data, refusal := phone.picture(session, webpID); mimeType != "image/webp" || !bytes.Equal(data, minimalLosslessWebP) {
		t.Fatalf("WebP readback = %q %d bytes (%s), want original WebP", mimeType, len(data), refusal)
	}

	largeJPEG := exifPortraitJPEGOverOneMiB(t)
	largeID, largeResult := phone.putAttachment(chatOwner, "portrait.jpg", largeJPEG)
	if protocol.Deref(largeResult.MediaType) != "image/jpeg" || protocol.Deref(largeResult.Width) != 60 || protocol.Deref(largeResult.Height) != 80 {
		t.Fatalf("portrait EXIF JPEG upload = %+v, want upright image/jpeg 60x80", largeResult)
	}
	if mimeType, scaled, refusal := phone.picture(session, largeID); refusal != "" || mimeType != "image/jpeg" {
		t.Fatalf("large portrait JPEG readback = %q %d bytes (%s), want image/jpeg", mimeType, len(scaled), refusal)
	} else {
		decoded, format, err := image.Decode(bytes.NewReader(scaled))
		if err != nil || format != "jpeg" || len(scaled) >= len(largeJPEG) || decoded.Bounds().Dx() != 60 || decoded.Bounds().Dy() != 80 {
			t.Fatalf("large portrait JPEG re-encode = %q %d bytes %v (%v), want smaller upright 60x80 JPEG", format, len(scaled), decoded.Bounds(), err)
		}
		topR, _, topB, _ := decoded.At(30, 10).RGBA()
		botR, _, botB, _ := decoded.At(30, 70).RGBA()
		if topR>>8 < 180 || topB>>8 > 80 || botB>>8 < 180 || botR>>8 > 80 {
			t.Fatalf("rotated portrait JPEG pixels top=(R:%d,B:%d) bottom=(R:%d,B:%d), want red top and blue bottom", topR>>8, topB>>8, botR>>8, botB>>8)
		}
	}

	if saved := phone.saveDraft(session, 1, "Compare [Picture 1] and [Picture 2]", jpegID, pngID); saved.Error != nil {
		t.Fatalf("chat_draft_save with JPEG & PNG = %+v", saved)
	}
	draftAwaited(app, protocol.Draft{
		Owner: protocol.DraftOwner{Kind: protocol.DraftKindChat, ID: session}, Generation: 1,
		Chat: &protocol.ChatDraft{
			Markdown: protocol.Ptr("Compare [Picture 1] and [Picture 2]"),
			Pictures: []protocol.ChatDraftPicture{
				{Number: 1, Picture: protocol.ChatPicture{ID: jpegID, MediaType: "image/jpeg", Width: 80, Height: 60}},
				{Number: 2, Picture: protocol.ChatPicture{ID: pngID, MediaType: "image/png", Width: 40, Height: 30}},
			},
		},
	})
	if mimeType, data, refusal := phone.picture(session, jpegID); mimeType != "image/jpeg" || !bytes.Equal(data, jpegBytes) {
		t.Fatalf("small JPEG readback = %q %d bytes (%s), want exact pass-through JPEG", mimeType, len(data), refusal)
	}
	if mimeType, data, refusal := phone.picture(session, pngID); mimeType != "image/png" || !bytes.Equal(data, pngBytes) {
		t.Fatalf("small PNG readback = %q %d bytes (%s), want exact pass-through PNG", mimeType, len(data), refusal)
	}

	unsentPicID, _ := phone.putAttachment(chatOwner, "unsent.png", pngBytes)
	if brought := phone.bringChatFile(session, unsentPicID); brought.Error == nil {
		t.Fatalf("chat_file_bring accepted an unsent chat picture: %+v", brought)
	}
	if mimeType, data, refusal := phone.picture(session, unsentPicID); mimeType != "image/png" || !bytes.Equal(data, pngBytes) {
		t.Fatalf("unsent picture after refused bring = %q %d bytes (%s), want still intact", mimeType, len(data), refusal)
	}
	if discarded := phone.discardAttachment(unsentPicID); discarded.Error != nil {
		t.Fatalf("discarding unsent chat picture failed: %s", *discarded.Error)
	}
	if left := attachmentFilesOnDisk(t, w.Dir, unsentPicID); len(left) != 0 {
		t.Fatalf("discarded unsent picture left files on disk: %v", left)
	}

	requireSubmitted(t, "submit JPEG & PNG pictures", phone.submit(homegateway.SubmitPrompt{
		Cmd: "submit_prompt", RequestID: "send-pics", SessionID: session, Text: "Look at these", Pictures: []string{jpegID, pngID},
	}))
	_, images := fake.received(t, w)
	wantImages := []string{base64.StdEncoding.EncodeToString(jpegBytes), base64.StdEncoding.EncodeToString(pngBytes)}
	if !slices.Equal(images, wantImages) {
		t.Fatalf("agent received %d images, want JPEG then PNG", len(images))
	}
	if refused := phone.discardAttachment(jpegID); refused.Error == nil || !strings.Contains(*refused.Error, "already sent") {
		t.Fatalf("discarding already-sent chat picture = %+v, want refusal naming already sent", refused)
	}
	if refused := phone.bringChatFile(session, jpegID); refused.Error == nil {
		t.Fatalf("chat_file_bring on already-sent chat picture = %+v, want refusal", refused)
	}
	if mimeType, data, refusal := phone.picture(session, jpegID); mimeType != "image/jpeg" || !bytes.Equal(data, jpegBytes) {
		t.Fatalf("already-sent JPEG after refused discard/bring = %q %d bytes (%s), want intact", mimeType, len(data), refusal)
	}

	cleaned := w.PassesOf(pausepoint.ChatAgentEndHandled)
	closeSession(t, w.Client(), session, "done")
	awaitClosed(app, session)
	<-cleaned
	for _, id := range []string{jpegID, pngID, gifID, webpID, largeID} {
		if left := attachmentFilesOnDisk(t, w.Dir, id); len(left) != 0 {
			t.Fatalf("closing chat left attachment files for %s: %v", id, left)
		}
	}
}

func TestAPhoneBringsNonImageChatFilesToHomeWithLostReplyRetryAndCleanup(t *testing.T) {
	fake := acpChatFake(fakeagent.Codex)
	w := newWorld(t, fake.harness)
	app := w.TrustedApp()
	setSetting(t, app, "phone_access_enabled", "true")
	session := fake.idle(t, w, app)
	phone, _ := welcomedPhone(t, w, app.SelectedProfile())

	chatOwner := homegateway.HomeGatewayAttachmentOwner{Kind: homegateway.HomeGatewayAttachmentOwnerKindChat, ID: session}
	pdfBytes := []byte("%PDF-1.4\n1 0 obj <<>> endobj\n%%EOF\n")
	pdfID, pdfPut := phone.putAttachment(chatOwner, "report.pdf", pdfBytes)
	if protocol.Deref(pdfPut.MediaType) != "application/pdf" || pdfPut.Width != nil || pdfPut.Height != nil {
		t.Fatalf("PDF upload = %+v, want application/pdf with no dimensions", pdfPut)
	}
	brought := phone.bringChatFile(session, pdfID)
	if brought.Error != nil || protocol.Deref(brought.Path) == "" {
		t.Fatalf("chat_file_bring PDF = %+v (error %q)", brought, protocol.Deref(brought.Error))
	}
	pdfPath := *brought.Path
	if !strings.HasPrefix(pdfPath, w.Dir+string(filepath.Separator)) || filepath.Base(pdfPath) != "report.pdf" {
		t.Fatalf("brought PDF path = %q, want under %q named report.pdf", pdfPath, w.Dir)
	}
	if got, err := os.ReadFile(pdfPath); err != nil || !bytes.Equal(got, pdfBytes) {
		t.Fatalf("brought PDF bytes = %d (%v), want %d", len(got), err, len(pdfBytes))
	}

	phone.leave()
	phone = phone.back()
	retried := phone.bringChatFile(session, pdfID)
	if retried.Error != nil || protocol.Deref(retried.Path) != pdfPath {
		t.Fatalf("retried chat_file_bring = %+v (error %q), want same path %q", retried, protocol.Deref(retried.Error), pdfPath)
	}
	if discarded := phone.discardAttachment(pdfID); discarded.Error != nil {
		t.Fatalf("discard after bring receipt failed: %s", *discarded.Error)
	}
	if left := attachmentFilesOnDisk(t, w.Dir, pdfID); len(left) != 0 {
		t.Fatalf("temporary PDF upload left after discard: %v", left)
	}
	if got, err := os.ReadFile(pdfPath); err != nil || !bytes.Equal(got, pdfBytes) {
		t.Fatalf("brought PDF vanished after temporary upload discard: %v", err)
	}

	svgBytes := []byte(`<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"></svg>`)
	svgID, svgPut := phone.putAttachment(chatOwner, "diagram.svg", svgBytes)
	if svgPut.Width != nil || svgPut.Height != nil {
		t.Fatalf("SVG upload returned image dimensions: %+v", svgPut)
	}
	svgBrought := phone.bringChatFile(session, svgID)
	if svgBrought.Error != nil || !strings.HasSuffix(protocol.Deref(svgBrought.Path), "/diagram.svg") {
		t.Fatalf("chat_file_bring SVG = %+v (error %q)", svgBrought, protocol.Deref(svgBrought.Error))
	}
	if got, err := os.ReadFile(*svgBrought.Path); err != nil || !bytes.Equal(got, svgBytes) {
		t.Fatalf("brought SVG bytes = %d (%v), want %d", len(got), err, len(svgBytes))
	}
	w.advance(time.Hour)
	if left := attachmentFilesOnDisk(t, w.Dir, svgID); len(left) != 0 {
		t.Fatalf("1-hour fallback did not clean up brought SVG upload: %v", left)
	}
	if got, err := os.ReadFile(*svgBrought.Path); err != nil || !bytes.Equal(got, svgBytes) {
		t.Fatalf("brought SVG in file-cache vanished after 1-hour upload cleanup: %v", err)
	}
}

func TestAPhoneAnswersAnAskWithQuestionAndNoteAttachmentsAndUnsentFilesExpire(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app, cli := w.TrustedApp(), w.Client()
	setSetting(t, app, "asks_enabled", "true")
	setSetting(t, app, "phone_access_enabled", "true")
	asker := w.Spawn(app, fakeagent.Claude, w.Path("shop"))
	agent := w.Launched(asker)
	phone, _ := welcomedPhone(t, w, app.SelectedProfile())

	asked, err := cli.AskOpen(protocol.SessionID(asker), "", screenshotAsk, "", w.Path("shop"))
	if err != nil {
		t.Fatal(err)
	}
	secondAsk, err := cli.AskOpen(protocol.SessionID(asker), "", screenshotAsk, "", w.Path("shop"))
	if err != nil {
		t.Fatal(err)
	}

	askOwner := homegateway.HomeGatewayAttachmentOwner{Kind: homegateway.HomeGatewayAttachmentOwnerKindAsk, ID: asked.ID}
	shotBytes := sampleJPEG(t, 120, 90)
	shotID := uuid.NewString()
	half := len(shotBytes) / 2
	if first := phone.putAttachmentChunk(askOwner, shotID, "banner.jpg", 0, shotBytes[:half], false); first.Error != nil || first.NextOffset != half {
		t.Fatalf("first ask chunk = %+v", first)
	}
	shotFinal := phone.putAttachmentChunk(askOwner, shotID, "banner.jpg", half, shotBytes[half:], true)
	if shotFinal.Error != nil || protocol.Deref(shotFinal.Bytes) != len(shotBytes) ||
		protocol.Deref(shotFinal.MediaType) != "image/jpeg" || shotFinal.Width != nil || shotFinal.Height != nil {
		t.Fatalf("final ask chunk = %+v, want image/jpeg with no chat dimensions", shotFinal)
	}
	logBytes := []byte("TypeError at banner.js:12\n")
	logID, _ := phone.putAttachment(askOwner, "console.txt", logBytes)

	abandonedID, _ := phone.putAttachment(askOwner, "abandoned.txt", []byte("never sent"))
	if discarded := phone.discardAttachment(abandonedID); discarded.Error != nil {
		t.Fatalf("discarding unsent ask attachment failed: %s", *discarded.Error)
	}
	if left := attachmentFilesOnDisk(t, w.Dir, abandonedID); len(left) != 0 {
		t.Fatalf("discarded ask attachment left files: %v", left)
	}

	secondOwner := homegateway.HomeGatewayAttachmentOwner{Kind: homegateway.HomeGatewayAttachmentOwnerKindAsk, ID: secondAsk.ID}
	expiredID, _ := phone.putAttachment(secondOwner, "forgotten.txt", []byte("left in draft"))

	note := "Console attached."
	answered := phone.sendAnswer(homegateway.HomeGatewayAskAnswerCommand{
		AskID: asked.ID,
		Answers: []homegateway.HomeGatewayAskAnswer{
			{Key: "q1", Picked: []string{"Yes"}},
			{Key: "q2", Picked: []string{}, Attachments: []string{shotID}},
		},
		Note:        &note,
		Attachments: []string{logID},
	})
	if answered.Error != nil {
		t.Fatalf("ask_answer with attachments failed: %s", *answered.Error)
	}

	typed := agent.Prompted()
	question, afterQuestion, _ := strings.Cut(typed, "## 2. If it looks wrong on your screen, attach a screenshot\n\n")
	underQuestion, notePart, _ := strings.Cut(afterQuestion, "They added:")
	if question == typed || !strings.Contains(underQuestion, `File "banner.jpg" (image/jpeg, `) ||
		!strings.Contains(underQuestion, "attn agent attachment "+shotID+" --out <path>") || strings.Contains(underQuestion, "console.txt") {
		t.Fatalf("agent prompt = %q, want banner.jpg under q2 alone", typed)
	}
	if !strings.Contains(notePart, `File "console.txt"`) || !strings.Contains(notePart, "attn agent attachment "+logID+" --out <path>") {
		t.Fatalf("agent prompt = %q, want console.txt under note", typed)
	}

	savesFile(t, w, asker, shotID, shotBytes)
	savesFile(t, w, asker, logID, logBytes)

	if refused := phone.discardAttachment(shotID); refused.Error == nil || !strings.Contains(*refused.Error, "already sent") {
		t.Fatalf("discarding committed ask attachment = %+v, want refusal", refused)
	}

	w.advance(time.Hour)
	if left := attachmentFilesOnDisk(t, w.Dir, expiredID); len(left) != 0 {
		t.Fatalf("unsent ask attachment did not expire after 1 hour: %v", left)
	}
	savesFile(t, w, asker, shotID, shotBytes)
	savesFile(t, w, asker, logID, logBytes)
}

func TestAPhoneAttachmentLimitsAndCrossProfileIsolation(t *testing.T) {
	fake := acpChatFake(fakeagent.Codex)
	w := newWorld(t, fake.harness, fakeagent.Claude)
	appA, cli := w.TrustedApp(), w.Client()
	setSetting(t, appA, "phone_access_enabled", "true")
	setSetting(t, appA, "asks_enabled", "true")

	chatA := fake.idle(t, w, appA)
	askerA := w.Spawn(appA, fakeagent.Claude, w.Path("shop"))
	w.Launched(askerA)
	askA, err := cli.AskOpen(protocol.SessionID(askerA), "", screenshotAsk, "", w.Path("shop"))
	if err != nil {
		t.Fatal(err)
	}
	phoneA, _ := welcomedPhone(t, w, appA.SelectedProfile())

	profileB := createProfile(appA, "Profile B")
	appB := w.AppOn(string(profileB.ID))
	chatB := fake.idle(t, w, appB)
	askerB := w.Spawn(appB, fakeagent.Claude, w.Path("shop-b"))
	w.Launched(askerB)
	askB, err := cli.AskOpen(protocol.SessionID(askerB), "", screenshotAsk, "", w.Path("shop-b"))
	if err != nil {
		t.Fatal(err)
	}
	phoneB, _ := welcomedPhone(t, w, string(profileB.ID))

	chatOwnerA := homegateway.HomeGatewayAttachmentOwner{Kind: homegateway.HomeGatewayAttachmentOwnerKindChat, ID: chatA}
	askOwnerA := homegateway.HomeGatewayAttachmentOwner{Kind: homegateway.HomeGatewayAttachmentOwnerKindAsk, ID: askA.ID}
	askOwnerB := homegateway.HomeGatewayAttachmentOwner{Kind: homegateway.HomeGatewayAttachmentOwnerKindAsk, ID: askB.ID}

	if overAsk := phoneA.putAttachmentChunk(askOwnerA, uuid.NewString(), "huge.bin", 50<<20, make([]byte, 1024), true); overAsk.Error == nil || !strings.Contains(*overAsk.Error, "50 MiB") {
		t.Fatalf("ask upload over 50 MiB = %+v, want 50 MiB refusal", overAsk)
	}
	if overChat := phoneA.putAttachmentChunk(chatOwnerA, uuid.NewString(), "huge.pdf", 50<<20, make([]byte, 1024), true); overChat.Error == nil || !strings.Contains(*overChat.Error, "50 MiB") {
		t.Fatalf("chat file upload over 50 MiB = %+v, want 50 MiB refusal", overChat)
	}
	bigPicID := uuid.NewString()
	pngHead := testworld.NoisePNG(t, 3, 20, 20)
	if staged := phoneA.putAttachmentChunk(chatOwnerA, bigPicID, "big.png", 0, pngHead, false); staged.Error != nil {
		t.Fatalf("staging PNG header failed: %s", *staged.Error)
	}
	if overPic := phoneA.putAttachmentChunk(chatOwnerA, bigPicID, "big.png", 20<<20, make([]byte, 1024), true); overPic.Error == nil || !strings.Contains(*overPic.Error, "20 MiB") {
		t.Fatalf("chat PNG upload over 20 MiB = %+v, want 20 MiB refusal", overPic)
	}
	pdfCapID := uuid.NewString()
	if staged := phoneA.putAttachmentChunk(chatOwnerA, pdfCapID, "big.pdf", 0, []byte("%PDF-1.4\n"), false); staged.Error != nil {
		t.Fatalf("staging PDF header failed: %s", *staged.Error)
	}
	if past20 := phoneA.putAttachmentChunk(chatOwnerA, pdfCapID, "big.pdf", 20<<20, make([]byte, 1024), true); past20.Error == nil || !strings.Contains(*past20.Error, "next_offset=") {
		t.Fatalf("non-image chat file past 20 MiB = %+v, want gap refusal naming next_offset=", past20)
	}

	if badKind := phoneA.putAttachmentChunk(homegateway.HomeGatewayAttachmentOwner{Kind: "quick_capture", ID: uuid.NewString()}, uuid.NewString(), "x.txt", 0, []byte("x"), true); badKind.Error == nil {
		t.Fatalf("invalid owner kind accepted: %+v", badKind)
	}
	if onTerminal := phoneA.putAttachmentChunk(homegateway.HomeGatewayAttachmentOwner{Kind: homegateway.HomeGatewayAttachmentOwnerKindChat, ID: askerA}, uuid.NewString(), "x.txt", 0, []byte("x"), true); onTerminal.Error == nil {
		t.Fatalf("chat upload targeting terminal session accepted: %+v", onTerminal)
	}
	sharedID := phoneA.sharesFile(uuid.NewString(), "shared.txt", []byte("shared"))
	if badDiscard := phoneA.discardAttachment(sharedID); badDiscard.Error == nil {
		t.Fatalf("attachment_discard accepted a quick_capture attachment: %+v", badDiscard)
	}

	chatFileA, _ := phoneA.putAttachment(chatOwnerA, "secret.pdf", []byte("%PDF-1.4\nsecret\n"))
	askFileA, _ := phoneA.putAttachment(askOwnerA, "note.txt", []byte("secret ask"))

	if crossChat := phoneB.putAttachmentChunk(chatOwnerA, uuid.NewString(), "x.txt", 0, []byte("x"), true); crossChat.Error == nil {
		t.Fatalf("cross-profile chat attachment_put accepted: %+v", crossChat)
	}
	if crossAsk := phoneB.putAttachmentChunk(askOwnerA, uuid.NewString(), "x.txt", 0, []byte("x"), true); crossAsk.Error == nil {
		t.Fatalf("cross-profile ask attachment_put accepted: %+v", crossAsk)
	}
	if crossReuse := phoneB.putAttachmentChunk(askOwnerB, askFileA, "note.txt", 0, []byte("secret ask"), true); crossReuse.Error == nil {
		t.Fatalf("cross-profile attachment_id reuse accepted: %+v", crossReuse)
	}
	if crossDiscard := phoneB.discardAttachment(chatFileA); crossDiscard.Error == nil {
		t.Fatalf("cross-profile attachment_discard accepted: %+v", crossDiscard)
	}
	if len(attachmentFilesOnDisk(t, w.Dir, chatFileA)) == 0 {
		t.Fatal("cross-profile attachment_discard deleted profile A's file")
	}
	if crossBringSession := phoneB.bringChatFile(chatA, chatFileA); crossBringSession.Error == nil {
		t.Fatalf("cross-profile chat_file_bring with profile A session accepted: %+v", crossBringSession)
	}
	if crossBringFile := phoneB.bringChatFile(chatB, chatFileA); crossBringFile.Error == nil {
		t.Fatalf("cross-profile chat_file_bring with profile B session and profile A attachment accepted: %+v", crossBringFile)
	}
	if crossAnswerNote := phoneB.sendAnswer(homegateway.HomeGatewayAskAnswerCommand{
		AskID:       askB.ID,
		Answers:     []homegateway.HomeGatewayAskAnswer{{Key: "q1", Picked: []string{"Yes"}}},
		Attachments: []string{askFileA},
	}); crossAnswerNote.Error == nil {
		t.Fatalf("cross-profile ask_answer note attachment accepted: %+v", crossAnswerNote)
	}
	if crossAnswerQuestion := phoneB.sendAnswer(homegateway.HomeGatewayAskAnswerCommand{
		AskID: askB.ID,
		Answers: []homegateway.HomeGatewayAskAnswer{
			{Key: "q1", Picked: []string{"Yes"}},
			{Key: "q2", Picked: []string{}, Attachments: []string{askFileA}},
		},
	}); crossAnswerQuestion.Error == nil {
		t.Fatalf("cross-profile ask_answer question attachment accepted: %+v", crossAnswerQuestion)
	}
}
