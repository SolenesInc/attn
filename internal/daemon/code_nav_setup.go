package daemon

import (
	"context"
	"errors"
	"fmt"
	"path/filepath"
	"strconv"
	"strings"
	"sync"

	"github.com/victorarias/attn/internal/codenav"
	"github.com/victorarias/attn/internal/delegationprefs"
	"github.com/victorarias/attn/internal/prompts"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/who"
)

type codeNavSetupKey struct {
	host       string
	repository string
	language   string
}

type codeNavSetups struct {
	mu        sync.Mutex
	launching map[codeNavSetupKey]bool
}

func (s *codeNavSetups) begin(key codeNavSetupKey) bool {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.launching[key] {
		return false
	}
	if s.launching == nil {
		s.launching = map[codeNavSetupKey]bool{}
	}
	s.launching[key] = true
	return true
}

func (s *codeNavSetups) end(key codeNavSetupKey) {
	s.mu.Lock()
	defer s.mu.Unlock()
	delete(s.launching, key)
}

func (d *Daemon) withCodeNavSetups(host string, review *protocol.ReviewBundle) *protocol.ReviewBundle {
	if review == nil || len(review.Navigation) == 0 {
		return review
	}
	setups, err := d.store.CodeNavSetups(d.machineFor(host).ID(), review.Repository)
	if err != nil {
		d.logf("code navigation setups of %s: %v", review.Repository, err)
		return review
	}
	if len(setups) == 0 {
		return review
	}
	shown := *review
	shown.Navigation = append([]protocol.ReviewNavigation(nil), review.Navigation...)
	for i, entry := range shown.Navigation {
		if session, ok := setups[entry.Language]; ok {
			shown.Navigation[i].SetupSessionID = protocol.Ptr(session)
		}
	}
	return &shown
}

func (d *Daemon) handleCodeNavSetupWS(client *wsClient, msg *protocol.CodeNavSetupMessage) {
	profileID := client.selectedProfile()
	d.life.Go("handleCodeNavSetupWS", func() {
		result := protocol.CodeNavSetupResultMessage{Event: protocol.EventCodeNavSetupResult, RequestID: msg.RequestID}
		if session, err := d.startCodeNavSetup(d.life.Context(), profileID, msg, client.caller); err != nil {
			result.Error = protocol.Ptr(err.Error())
		} else {
			result.Success, result.SessionID = true, protocol.Ptr(session)
		}
		d.sendToClient(client, &result)
	})
}

func (d *Daemon) startCodeNavSetup(ctx context.Context, profileID string, msg *protocol.CodeNavSetupMessage, by who.Actor) (protocol.SessionID, error) {
	if msg.State != codenav.StateMissing && msg.State != codenav.StateFailed {
		return "", fmt.Errorf("setup is for a language with no working server; %s is %s", msg.Language, msg.State)
	}
	if !filepath.IsAbs(msg.Repository) {
		return "", fmt.Errorf("repository %q is not an absolute path", msg.Repository)
	}
	desktop, err := d.profileStore(profileID).GetDesktop(msg.DesktopID)
	if err != nil {
		return "", fmt.Errorf("desktop %s: %w", msg.DesktopID, err)
	}
	host := protocol.Deref(msg.Host)
	key := codeNavSetupKey{host: host, repository: msg.Repository, language: msg.Language}
	if !d.codeNavSetups.begin(key) {
		return "", fmt.Errorf("a setup of %s in %s is already starting", msg.Language, msg.Repository)
	}
	session, err := d.launchCodeNavSetup(ctx, msg, desktop.ProfileID, by)
	if err == nil {
		err = d.store.RecordCodeNavSetup(d.machineFor(host).ID(), msg.Repository, msg.Language, session)
	}
	d.codeNavSetups.end(key)
	if err != nil {
		return "", err
	}
	d.reviewsOfRepositoryChanged(host, msg.Repository)
	return session, nil
}

func (d *Daemon) launchCodeNavSetup(ctx context.Context, msg *protocol.CodeNavSetupMessage, profileID string, by who.Actor) (protocol.SessionID, error) {
	host := protocol.Deref(msg.Host)
	brief := prompts.RenderText("code-navigation", "setup", prompts.Values{
		"language":   msg.Language,
		"repository": msg.Repository,
		"document":   msg.Document,
		"file":       msg.File,
		"failed":     strconv.FormatBool(msg.State == codenav.StateFailed),
		"reason":     protocol.Deref(msg.Detail),
	})
	delegate := &protocol.DelegateMessage{
		Cmd:        protocol.CmdDelegate,
		RequestID:  protocol.Deref(msg.RequestID),
		ProfileID:  protocol.Ptr(profileID),
		Assignment: protocol.DelegateAssignment{Kind: protocol.DelegateAssignmentKindNew, Brief: protocol.Ptr(brief)},
		Cwd:        msg.Repository,
	}
	switch agent := harnessID(protocol.Deref(msg.Agent)); {
	case agent != "":
		delegate.Agent = protocol.Ptr(agent)
	case d.delegationFallbackReady():
		delegate.Fallback = protocol.Ptr(true)
	default:
		return "", fmt.Errorf("setting up code navigation names its harness: %s", d.harnessChoices())
	}
	if host != "" {
		delegate.Host = protocol.Ptr(host)
	}
	inspection, err := d.requireCheckout(host, msg.Repository, nil)
	if err != nil {
		return "", err
	}
	if inspection.Branch != "" {
		delegate.Checkout = &protocol.DelegateCheckout{Kind: protocol.DelegateCheckoutKindReuse, Branch: inspection.Branch}
		delegate.AllowWorktreeReuse = protocol.Ptr(true)
	} else {
		delegate.Cwd = "~"
	}
	operation, err := d.startDelegationForeground(ctx, delegate, by)
	if err == nil {
		operation, err = d.awaitDelegationSettled(profileID, operation.OperationID, nil)
	}
	if err != nil {
		return "", err
	}
	if operation.State == protocol.DelegationOperationStateFailed {
		if operation.Failure != nil {
			return "", errors.New(operation.Failure.Message)
		}
		return "", errors.New(operation.Progress)
	}
	return operation.SessionID, nil
}

func validateCodeNavSetupOffer(value string) error {
	switch strings.TrimSpace(value) {
	case "", "off":
		return nil
	}
	return fmt.Errorf("the setup offer is off, or empty to offer setup: %s", value)
}

func (d *Daemon) delegationFallbackReady() bool {
	cfg, err := d.store.GetDelegationPreferences()
	return err == nil && delegationprefs.Active(prompts.ExpandDelegationPreferences(cfg)).Fallback != nil
}

func (d *Daemon) reviewsOfRepositoryChanged(host, repository string) {
	delivery := &d.home.desktopTiles
	delivery.mu.Lock()
	for document, held := range delivery.documents {
		if document.host == host && held.serial > 0 && held.review != nil && held.review.Repository == repository {
			held.serial++
		}
	}
	delivery.mu.Unlock()
	d.nudgeDesktopTileContent()
}
