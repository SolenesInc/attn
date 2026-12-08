package daemon

import (
	"errors"
	"fmt"
	"strings"
	"unicode/utf8"

	"github.com/victorarias/attn/internal/inbox"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/protocol/homegateway"
	"github.com/victorarias/attn/internal/setting"
	"github.com/victorarias/attn/internal/store"
	"github.com/victorarias/attn/internal/who"
)

// artifactQuoteRunes is how much of an element's visible text, and of its path, the agent reads (F10 on s-177022).
const artifactQuoteRunes = 120

// artifactReceiver is the address comments on the artifact go to: the tender of the seed that owns it, else the session
// that published its latest version while that session runs.
func (d *Daemon) artifactReceiver(a store.Artifact) (who.Address, bool) {
	if !a.WithdrawnAt.IsZero() {
		return who.Address{}, false
	}
	if a.Owner.SeedID != "" {
		if seed, _, err := d.readSeed(a.Owner.SeedID); err == nil && !seed.Tender.IsZero() {
			return who.ToTenderOf(seed.ID), true
		}
	}
	publisher := protocol.SessionID(a.Latest().PublishedBy)
	if publisher == "" {
		return who.Address{}, false
	}
	return d.workMailOf(publisher)
}

func (d *Daemon) handleArtifactComment(client *wsClient, msg *protocol.ArtifactCommentMessage) {
	profileID := client.selectedProfile()
	d.life.Go("handleArtifactComment", func() {
		result := protocol.ArtifactCommentResultMessage{Event: protocol.EventArtifactCommentResult, RequestID: msg.RequestID}
		if err := d.commentOnArtifact(profileID, *msg); err != nil {
			result.Error = protocol.Ptr(err.Error())
		} else {
			result.Success = true
		}
		d.sendToClient(client, result)
	})
}

func (d *Daemon) homeGatewayArtifactComment(conn *homeGatewayConn, command homegateway.HomeGatewayArtifactCommentCommand) error {
	msg := protocol.ArtifactCommentMessage{
		ArtifactID: command.ArtifactID, Version: command.Version,
		Window:   protocol.ArtifactWindow{Width: command.Window.Width, Height: command.Window.Height},
		Comments: make([]protocol.ArtifactComment, 0, len(command.Comments)),
	}
	for _, c := range command.Comments {
		box := protocol.ArtifactBox{X: c.Box.X, Y: c.Box.Y, Width: c.Box.Width, Height: c.Box.Height}
		msg.Comments = append(msg.Comments, protocol.ArtifactComment{Text: c.Text, Path: c.Path, Box: box, Words: c.Words})
	}
	result := homegateway.HomeGatewayArtifactCommentResult{Event: "artifact_comment_result", RequestID: command.RequestID, ArtifactID: command.ArtifactID}
	if err := d.commentOnArtifact(conn.phone.ProfileID, msg); err != nil {
		result.Error = protocol.Ptr(err.Error())
	}
	return homeGatewaySend(conn, result)
}

func artifactCommentUnread(to homeGatewayAddress, why string) any {
	return homegateway.HomeGatewayArtifactCommentResult{Event: "artifact_comment_result", RequestID: to.RequestID, ArtifactID: to.ArtifactID, Error: &why}
}

// commentOnArtifact types the user's comments on a version of an artifact of profileID into its receiver's conversation,
// as one message in the user's voice.
func (d *Daemon) commentOnArtifact(profileID string, msg protocol.ArtifactCommentMessage) error {
	if !d.on(setting.ArtifactsEnabled) {
		return setting.ArtifactsEnabled.Refusal()
	}
	id := strings.TrimSpace(msg.ArtifactID)
	artifact, err := d.store.Artifact(id)
	if errors.Is(err, store.ErrArtifactNotFound) || err == nil && artifact.ProfileID != profileID {
		return fmt.Errorf("no artifact %s", id)
	}
	if err != nil {
		return err
	}
	if !artifact.WithdrawnAt.IsZero() {
		return fmt.Errorf("artifact %s was withdrawn, so your comments were not sent", artifact.Name)
	}
	if _, ok := artifact.Version(msg.Version); !ok {
		return fmt.Errorf("artifact %s has versions 1 to %d", artifact.Name, len(artifact.Versions))
	}
	if len(msg.Comments) == 0 {
		return errors.New("there are no comments to send")
	}
	for _, comment := range msg.Comments {
		if strings.TrimSpace(comment.Words) == "" {
			return errors.New("a comment has no words")
		}
	}
	to, ok := d.artifactReceiver(artifact)
	if !ok {
		return fmt.Errorf("%s, so no agent receives your comments on artifact %s", artifactWithoutReceiver(artifact), artifact.Name)
	}
	text := artifactCommentsText(artifact.Name, msg.Version, msg.Window, msg.Comments)
	if _, err := d.sendToInbox(inbox.Item{To: to, Kind: inbox.ArtifactComments, Source: artifact.ID, Text: text}); err != nil {
		return err
	}
	if holder := d.inboxHolder(to); holder != nil && holder.State != protocol.SessionStatePendingApproval {
		d.handBackTurn(holder.ID)
	}
	return nil
}

func artifactWithoutReceiver(a store.Artifact) string {
	if a.Owner.SeedID != "" {
		return "nobody tends seed " + a.Owner.SeedID + " and the session that published it has ended"
	}
	return "the session that published it has ended"
}

// artifactCommentsText is the message a batch of comments becomes, as F10 on s-177022 gives it.
func artifactCommentsText(name string, version int, window protocol.ArtifactWindow, comments []protocol.ArtifactComment) string {
	var out strings.Builder
	fmt.Fprintf(&out, "The user commented on artifact %s (version %d), seen in a %d×%d window:\n", name, version, window.Width, window.Height)
	for i, comment := range comments {
		spot := "an element with no text"
		if text := artifactQuote(comment.Text); text != "" {
			spot = "“" + text + "”"
		}
		where := fmt.Sprintf("%d×%d at %d,%d", comment.Box.Width, comment.Box.Height, comment.Box.X, comment.Box.Y)
		if path := artifactQuote(comment.Path); path != "" {
			where = path + ", " + where
		}
		words := strings.TrimSpace(comment.Words)
		if strings.Contains(words, "\n") {
			words = "\n   > " + strings.ReplaceAll(words, "\n", "\n   > ")
		} else {
			words = " " + words
		}
		fmt.Fprintf(&out, "\n%d. On %s (%s):%s", i+1, spot, where, words)
	}
	return out.String()
}

func artifactQuote(text string) string {
	text = strings.Join(strings.Fields(text), " ")
	if utf8.RuneCountInString(text) <= artifactQuoteRunes {
		return text
	}
	return string([]rune(text)[:artifactQuoteRunes]) + "…"
}
