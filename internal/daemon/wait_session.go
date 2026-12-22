package daemon

import (
	"context"
	"fmt"
	"strconv"
	"time"

	"github.com/google/uuid"
	"github.com/victorarias/attn/internal/prompts"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/sessionmonitor"
)

func (d *Daemon) handleWaitSession(msg *protocol.WaitSessionMessage) error {
	sessionID := protocol.TrimID(msg.SessionID)
	profileID, err := d.store.SessionProfileID(sessionID)
	ps := d.profileStore(profileID)
	if err != nil || ps.GetSession(sessionID) == nil {
		return fmt.Errorf("unknown live session %s", sessionID)
	}
	if !msg.Until.After(d.clock.Wall()) {
		return fmt.Errorf("session %s: a wait until %s is in the past; choose a future time", sessionID, msg.Until.Format(time.RFC3339))
	}
	request := prompts.RenderText("session", "wait-request", prompts.Values{
		"until":       msg.Until.Local().Format(time.RFC3339),
		"agent_tools": strconv.FormatBool(d.sessionCarriesAgentTools(sessionID)),
	})
	delivery := sessionmonitor.ComposedInput(uuid.NewString(), request)
	delivery.ExpectedConversation = ps.GetSessionConversation(sessionID).NativeID
	attempt := d.placeDelivery(context.Background(), sessionID, delivery)
	if attempt.Stage != sessionmonitor.Placed {
		return fmt.Errorf("session %s: could not ask the agent to wait: %w", sessionID, attempt.Err)
	}
	return nil
}
