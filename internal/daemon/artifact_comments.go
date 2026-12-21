package daemon

import (
	"errors"
	"fmt"
	"strings"
	"unicode/utf8"

	"github.com/victorarias/attn/internal/inbox"
	"github.com/victorarias/attn/internal/profiles"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/protocol/homegateway"
	"github.com/victorarias/attn/internal/setting"
	"github.com/victorarias/attn/internal/store"
	"github.com/victorarias/attn/internal/who"
)

// artifactQuoteRunes is how much of an element's visible text, and of its path, the agent reads (F10 on s-177022).
const artifactQuoteRunes = 120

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
		ArtifactID: command.ArtifactID,
		Window:     protocol.ArtifactWindow{Width: command.Window.Width, Height: command.Window.Height},
		Comments:   make([]protocol.ArtifactComment, 0, len(command.Comments)),
	}
	for _, c := range command.Comments {
		box := protocol.ArtifactBox{X: c.Box.X, Y: c.Box.Y, Width: c.Box.Width, Height: c.Box.Height}
		msg.Comments = append(msg.Comments, protocol.ArtifactComment{Version: c.Version, Text: c.Text, Path: c.Path, Box: box, Words: c.Words})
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

func (d *Daemon) commentOnArtifact(profileID string, msg protocol.ArtifactCommentMessage) error {
	if !d.on(setting.ArtifactsEnabled) {
		return setting.ArtifactsEnabled.Refusal()
	}
	id := strings.TrimSpace(msg.ArtifactID)
	artifact, err := d.profileStore(profileID).Artifact(id)
	if errors.Is(err, store.ErrArtifactNotFound) || profiles.CodeOf(err) == profiles.CodeCrossProfile || err == nil && artifact.ProfileID != profileID {
		return fmt.Errorf("no artifact %s", id)
	}
	if err != nil {
		return err
	}
	if !artifact.WithdrawnAt.IsZero() {
		return fmt.Errorf("artifact %s was withdrawn, so your comments were not sent", artifact.Name)
	}
	if len(msg.Comments) == 0 {
		return errors.New("there are no comments to send")
	}
	for _, comment := range msg.Comments {
		if _, ok := artifact.Version(comment.Version); !ok {
			return fmt.Errorf("artifact %s has versions 1 to %d", artifact.Name, len(artifact.Versions))
		}
		if strings.TrimSpace(comment.Words) == "" {
			return errors.New("a comment has no words")
		}
	}
	to, ok := d.artifactReceiver(artifact)
	if !ok {
		return fmt.Errorf("%s, so no agent receives your comments on artifact %s", d.artifactWithoutReceiver(artifact), artifact.Name)
	}
	text := artifactCommentsText(artifact.Name, msg.Window, msg.Comments)
	if _, err := d.sendToInbox(inbox.Item{To: to, Kind: inbox.ArtifactComments, Source: artifact.ID, Text: text}); err != nil {
		return err
	}
	if holder := d.inboxHolder(to); holder != nil && holder.State != protocol.SessionStatePendingApproval {
		d.handBackTurn(holder.ID)
	}
	return nil
}

// artifactReceiverSaid is what an artifact's /events stream says of who receives comments on it: a name, or why nobody does.
type artifactReceiverSaid struct {
	To   string `json:"to,omitempty"`
	None string `json:"none,omitempty"`
}

func (d *Daemon) artifactReceiverSaid(a store.Artifact) artifactReceiverSaid {
	to, ok := d.artifactReceiver(a)
	if !ok {
		return artifactReceiverSaid{None: d.artifactWithoutReceiver(a)}
	}
	if name, held := d.addresseeName(to); held {
		return artifactReceiverSaid{To: name}
	}
	seedID, _ := to.TenderOf()
	return artifactReceiverSaid{To: "the tender of “" + d.seedTitle(seedID) + "”"}
}

func (d *Daemon) artifactWithoutReceiver(a store.Artifact) string {
	switch {
	case !a.WithdrawnAt.IsZero():
		return "it was withdrawn"
	case a.Owner.SeedID != "":
		return "nobody tends “" + d.seedTitle(a.Owner.SeedID) + "” and the session that published it has ended"
	default:
		return "the session that published it has ended"
	}
}

func (d *Daemon) seedTitle(id string) string {
	if seed, _, err := d.readSeed(id); err == nil {
		return seed.Title
	}
	return id
}

// artifactCommentsText is the message a batch of comments becomes, as F10 on s-177022 gives it: the version once when
// every comment is on the same one, else on each comment.
func artifactCommentsText(name string, window protocol.ArtifactWindow, comments []protocol.ArtifactComment) string {
	one := true
	for _, comment := range comments {
		one = one && comment.Version == comments[0].Version
	}
	var out strings.Builder
	if one {
		fmt.Fprintf(&out, "The user commented on artifact %s (version %d), seen in a %d×%d window:\n", name, comments[0].Version, window.Width, window.Height)
	} else {
		fmt.Fprintf(&out, "The user commented on artifact %s, seen in a %d×%d window:\n", name, window.Width, window.Height)
	}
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
		if !one {
			spot = fmt.Sprintf("%s in version %d", spot, comment.Version)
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
