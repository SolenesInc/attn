package store

import (
	"database/sql"
	"encoding/json"
	"errors"
	"strconv"
	"strings"
	"time"

	"github.com/victorarias/attn/internal/analytics"
	"github.com/victorarias/attn/internal/bot"
	"github.com/victorarias/attn/internal/inbox"
	"github.com/victorarias/attn/internal/layouttree"
	"github.com/victorarias/attn/internal/profiles"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/who"
)

var (
	ErrProfileRequired = errors.New("profile_id is required")
	ErrCrossProfile    = profiles.Errorf(profiles.CodeCrossProfile, "target belongs to another profile")
)

type ProfileStore struct {
	store     *Store
	profileID string
}

func (s *Store) ForProfile(profileID string) ProfileStore {
	return ProfileStore{store: s, profileID: strings.TrimSpace(profileID)}
}

func (p ProfileStore) ProfileID() string {
	return p.profileID
}

func (p ProfileStore) valid() bool {
	return p.store != nil && p.profileID != ""
}

func (p ProfileStore) OwnsSession(id protocol.SessionID) bool {
	if !p.valid() {
		return false
	}
	id = protocol.TrimID(id)
	if id == "" {
		return false
	}
	if session := p.store.Get(id); session != nil {
		return session.ProfileID == p.profileID
	}
	owner, err := p.store.SessionProfileID(id)
	return err == nil && owner == p.profileID
}

func (p ProfileStore) requireSession(id protocol.SessionID) error {
	if !p.valid() {
		return ErrProfileRequired
	}
	id = protocol.TrimID(id)
	if id == "" {
		return nil
	}
	if session := p.store.Get(id); session != nil {
		if session.ProfileID != p.profileID {
			return profiles.Errorf(profiles.CodeCrossProfile, "session %s belongs to another profile", id)
		}
		return nil
	}
	owner, err := p.store.SessionProfileID(id)
	if err != nil {
		if errors.Is(err, sql.ErrNoRows) {
			return nil
		}
		return err
	}
	if owner != "" && owner != p.profileID {
		return profiles.Errorf(profiles.CodeCrossProfile, "session %s belongs to another profile", id)
	}
	return nil
}

func (p ProfileStore) requireDesktop(id string) error {
	if !p.valid() {
		return ErrProfileRequired
	}
	id = strings.TrimSpace(id)
	if id == "" {
		return nil
	}
	desktop, err := p.store.GetDesktop(id)
	if err != nil {
		return err
	}
	if desktop.ProfileID != p.profileID {
		return profiles.Errorf(profiles.CodeCrossProfile, "desktop %s belongs to another profile", id)
	}
	return nil
}

func (p ProfileStore) requireTile(id string) error {
	if !p.valid() {
		return ErrProfileRequired
	}
	id = strings.TrimSpace(id)
	if id == "" {
		return nil
	}
	owner, err := p.store.TileProfileID(id)
	if err != nil {
		return err
	}
	if owner != "" && owner != p.profileID {
		return profiles.Errorf(profiles.CodeCrossProfile, "tile %s belongs to another profile", id)
	}
	return nil
}

func (p ProfileStore) askOwnerProfile(ask Ask) (string, error) {
	if ask.SessionID != "" {
		if session := p.store.Get(ask.SessionID); session != nil {
			return session.ProfileID, nil
		}
		if owner, err := p.store.SessionProfileID(ask.SessionID); err == nil && owner != "" {
			return owner, nil
		}
	}
	if sessionID, ok := ask.To.Session(); ok {
		if session := p.store.Get(sessionID); session != nil {
			return session.ProfileID, nil
		}
		if owner, err := p.store.SessionProfileID(sessionID); err == nil && owner != "" {
			return owner, nil
		}
	}
	if member, ok := ask.To.Member(); ok {
		if owner, err := p.store.CrewProfile(member.String()); err == nil && owner != "" {
			return owner, nil
		}
	}
	return "", nil
}

func (p ProfileStore) requireAsk(ask Ask) error {
	owner, err := p.askOwnerProfile(ask)
	if err != nil {
		return err
	}
	if owner != "" && owner != p.profileID {
		return profiles.Errorf(profiles.CodeCrossProfile, "ask %s belongs to another profile", ask.ID)
	}
	return nil
}

func (p ProfileStore) ListSessions(stateFilter string) []*protocol.Session {
	if !p.valid() {
		return nil
	}
	return p.store.ListForProfile(p.profileID, stateFilter)
}

func (p ProfileStore) GetSession(id protocol.SessionID) *protocol.Session {
	if !p.valid() {
		return nil
	}
	session := p.store.Get(id)
	if session == nil || session.ProfileID != p.profileID {
		return nil
	}
	return session
}

func (p ProfileStore) SessionLedger(query SessionLedgerQuery) (SessionLedgerPage, error) {
	if !p.valid() {
		return SessionLedgerPage{}, ErrProfileRequired
	}
	query.ProfileID = p.profileID
	return p.store.SessionLedger(query)
}

func (p ProfileStore) SessionLedgerEntry(id protocol.SessionID) *protocol.SessionLedgerEntry {
	if !p.valid() {
		return nil
	}
	entry := p.store.SessionLedgerEntry(id)
	if entry == nil || entry.ProfileID != p.profileID {
		return nil
	}
	return entry
}

func (p ProfileStore) ClosedSessionsNamed(ref string, limit int) ([]protocol.SessionLedgerEntry, error) {
	if !p.valid() {
		return nil, ErrProfileRequired
	}
	return p.store.ClosedSessionsNamed(ref, p.profileID, limit)
}

func (p ProfileStore) UpdateSessionLabel(id protocol.SessionID, label string, facts ...BusEvent) error {
	if err := p.requireSession(id); err != nil {
		return err
	}
	return p.store.UpdateSessionLabel(id, label, facts...)
}

func (p ProfileStore) SetSessionPriority(id protocol.SessionID, priority bool) bool {
	if !p.OwnsSession(id) {
		return false
	}
	return p.store.SetSessionPriority(id, priority)
}

func (p ProfileStore) SetSessionContextWindowCap(id protocol.SessionID, cap int) bool {
	if !p.OwnsSession(id) {
		return false
	}
	return p.store.SetSessionContextWindowCap(id, cap)
}

func (p ProfileStore) SetSessionRouting(id protocol.SessionID, routing string) error {
	if err := p.requireSession(id); err != nil {
		return err
	}
	return p.store.SetSessionRouting(id, routing)
}

func (p ProfileStore) SessionFocusTimes() (map[protocol.SessionID]string, error) {
	if !p.valid() {
		return nil, ErrProfileRequired
	}
	all, err := p.store.SessionFocusTimes()
	if err != nil {
		return nil, err
	}
	owned := map[protocol.SessionID]string{}
	for _, s := range p.store.ListForProfile(p.profileID, "") {
		if ts, ok := all[s.ID]; ok {
			owned[s.ID] = ts
		}
	}
	return owned, nil
}

func (p ProfileStore) RecordSessionFocus(id protocol.SessionID, at time.Time) error {
	if err := p.requireSession(id); err != nil {
		return err
	}
	return p.store.RecordSessionFocus(id, at)
}

func (p ProfileStore) SessionPlacement(id protocol.SessionID) (profiles.Placement, bool, error) {
	if err := p.requireSession(id); err != nil {
		return profiles.Placement{}, false, err
	}
	return p.store.SessionPlacement(id)
}

func (p ProfileStore) GetSessionExitScreen(id protocol.SessionID) *SessionExitScreen {
	if !p.OwnsSession(id) {
		return nil
	}
	return p.store.GetSessionExitScreen(id)
}

func (p ProfileStore) GetSessionExit(id protocol.SessionID) *protocol.TerminalExit {
	if !p.OwnsSession(id) {
		return nil
	}
	return p.store.GetSessionExit(id)
}

func (p ProfileStore) GetSessionAnnotationDraft(id protocol.SessionID) (*SessionAnnotationDraft, error) {
	if err := p.requireSession(id); err != nil {
		return nil, err
	}
	return p.store.GetSessionAnnotationDraft(id)
}

func (p ProfileStore) SaveSessionAnnotationDraft(id protocol.SessionID, annotationsJSON, note string, generation int, now time.Time) error {
	if err := p.requireSession(id); err != nil {
		return err
	}
	return p.store.SaveSessionAnnotationDraft(id, annotationsJSON, note, generation, now)
}

func (p ProfileStore) ClearSessionAnnotationDraft(id protocol.SessionID, generation int, now time.Time) error {
	if err := p.requireSession(id); err != nil {
		return err
	}
	return p.store.ClearSessionAnnotationDraft(id, generation, now)
}

func (p ProfileStore) GetSessionActivity(id protocol.SessionID) SessionActivity {
	if !p.OwnsSession(id) {
		return SessionActivity{}
	}
	return p.store.GetSessionActivity(id)
}

func (p ProfileStore) GetSessionConversation(id protocol.SessionID) SessionConversation {
	if !p.OwnsSession(id) {
		return SessionConversation{}
	}
	return p.store.GetSessionConversation(id)
}

func (p ProfileStore) StartedConversationDirectories() []string {
	if !p.valid() {
		return nil
	}
	return p.store.StartedConversationDirectories(p.profileID)
}

func (p ProfileStore) StartedRepositoryOrigins() []string {
	if !p.valid() {
		return nil
	}
	return p.store.StartedRepositoryOrigins(p.profileID)
}

func (p ProfileStore) OpenSessionHolding(nativeID string) protocol.SessionID {
	if !p.valid() {
		return ""
	}
	return p.store.OpenSessionHolding(p.profileID, nativeID)
}

func (p ProfileStore) OpenSessionHoldingOnHost(host, nativeID string) protocol.SessionID {
	if !p.valid() {
		return ""
	}
	return p.store.OpenSessionHoldingOnHost(p.profileID, host, nativeID)
}

func (p ProfileStore) OpenSessionHoldingOutside(nativeID string) protocol.SessionID {
	if !p.valid() {
		return ""
	}
	return p.store.OpenSessionHoldingOutside(p.profileID, nativeID)
}

func (p ProfileStore) Arrangement() (profiles.Profile, []profiles.Desktop, error) {
	if !p.valid() {
		return profiles.Profile{}, nil, ErrProfileRequired
	}
	return p.store.ProfileArrangement(p.profileID)
}

func (p ProfileStore) ArrangementSeq() (profiles.Profile, []profiles.Desktop, int64, error) {
	if !p.valid() {
		return profiles.Profile{}, nil, 0, ErrProfileRequired
	}
	return p.store.ProfileArrangementSeq(p.profileID)
}

func (p ProfileStore) HomeDesktop() (profiles.Desktop, error) {
	if !p.valid() {
		return profiles.Desktop{}, ErrProfileRequired
	}
	return p.store.HomeDesktop(p.profileID)
}

func (p ProfileStore) ResetHomeDesktop() ([]profiles.Desktop, error) {
	if !p.valid() {
		return nil, ErrProfileRequired
	}
	return p.store.ResetHomeDesktop(p.profileID)
}

func (p ProfileStore) CreateDesktop(name string, shortcutSlot int, takeFreeSlot bool) (profiles.Profile, profiles.Desktop, error) {
	if !p.valid() {
		return profiles.Profile{}, profiles.Desktop{}, ErrProfileRequired
	}
	return p.store.CreateDesktop(p.profileID, name, shortcutSlot, takeFreeSlot)
}

func (p ProfileStore) GetDesktop(id string) (profiles.Desktop, error) {
	if !p.valid() {
		return profiles.Desktop{}, ErrProfileRequired
	}
	desktop, err := p.store.GetDesktop(id)
	if err != nil {
		return profiles.Desktop{}, err
	}
	if desktop.ProfileID != p.profileID {
		return profiles.Desktop{}, profiles.Errorf(profiles.CodeCrossProfile, "desktop %s belongs to another profile", id)
	}
	return desktop, nil
}

func (p ProfileStore) RenameDesktop(id, name string) (profiles.Desktop, error) {
	if err := p.requireDesktop(id); err != nil {
		return profiles.Desktop{}, err
	}
	return p.store.RenameDesktop(id, name)
}

func (p ProfileStore) ReorderDesktop(id, previousID, nextID string) (profiles.Desktop, error) {
	if err := p.requireDesktop(id); err != nil {
		return profiles.Desktop{}, err
	}
	if err := p.requireDesktop(previousID); err != nil {
		return profiles.Desktop{}, err
	}
	if err := p.requireDesktop(nextID); err != nil {
		return profiles.Desktop{}, err
	}
	return p.store.ReorderDesktop(id, previousID, nextID)
}

func (p ProfileStore) SetDesktopOrder(ids []string) ([]profiles.Desktop, error) {
	if !p.valid() {
		return nil, ErrProfileRequired
	}
	for _, id := range ids {
		if err := p.requireDesktop(id); err != nil {
			return nil, err
		}
	}
	return p.store.SetDesktopOrder(p.profileID, ids)
}

func (p ProfileStore) CloseDesktop(id string, expectedRevision int64) (profiles.Profile, error) {
	if err := p.requireDesktop(id); err != nil {
		return profiles.Profile{}, err
	}
	return p.store.CloseDesktop(id, expectedRevision)
}

func (p ProfileStore) SetCurrentDesktop(desktopID string) (profiles.Profile, error) {
	if err := p.requireDesktop(desktopID); err != nil {
		return profiles.Profile{}, err
	}
	return p.store.SetCurrentDesktop(p.profileID, desktopID)
}

func (p ProfileStore) SetActiveTile(desktopID, tileID string) (profiles.Profile, profiles.Desktop, error) {
	if err := p.requireDesktop(desktopID); err != nil {
		return profiles.Profile{}, profiles.Desktop{}, err
	}
	return p.store.SetActivePane(desktopID, tileID)
}

func (p ProfileStore) ShowTile(desktopID, tileID string) (profiles.Profile, profiles.Desktop, string, error) {
	if err := p.requireDesktop(desktopID); err != nil {
		return profiles.Profile{}, profiles.Desktop{}, "", err
	}
	if err := p.requireTile(tileID); err != nil {
		return profiles.Profile{}, profiles.Desktop{}, "", err
	}
	return p.store.ShowLeaf(desktopID, tileID)
}

func (p ProfileStore) ShowSession(sessionID protocol.SessionID) (profiles.Profile, profiles.Desktop, string, error) {
	if err := p.requireSession(sessionID); err != nil {
		return profiles.Profile{}, profiles.Desktop{}, "", err
	}
	return p.store.ShowSession(sessionID)
}

func (p ProfileStore) EditDesktopArrangement(id string, edit func(desktop profiles.Desktop) (profiles.Desktop, error)) (profiles.Desktop, error) {
	if err := p.requireDesktop(id); err != nil {
		return profiles.Desktop{}, err
	}
	return p.store.EditDesktopArrangement(id, edit)
}

func (p ProfileStore) RemoveTile(desktopID, tileID string) (profiles.Desktop, error) {
	if err := p.requireDesktop(desktopID); err != nil {
		return profiles.Desktop{}, err
	}
	return p.store.RemoveLeaf(desktopID, tileID)
}

func (p ProfileStore) SetDesktopWantedWidth(desktopID, tileID string, cols, areaCols int) (profiles.Desktop, error) {
	if err := p.requireDesktop(desktopID); err != nil {
		return profiles.Desktop{}, err
	}
	return p.store.SetDesktopWantedWidth(desktopID, tileID, cols, areaCols)
}

func (p ProfileStore) SetDesktopAccordion(desktopID, tileID string, on bool) (profiles.Desktop, error) {
	if err := p.requireDesktop(desktopID); err != nil {
		return profiles.Desktop{}, err
	}
	return p.store.SetDesktopAccordion(desktopID, tileID, on)
}

func (p ProfileStore) SetDesktopNarrowestCols(id string, cols int) (profiles.Desktop, error) {
	if err := p.requireDesktop(id); err != nil {
		return profiles.Desktop{}, err
	}
	return p.store.SetDesktopNarrowestCols(id, cols)
}

func (p ProfileStore) PopOutTile(desktopID, tileID string, frame layouttree.TileWindow) (profiles.Desktop, error) {
	if err := p.requireDesktop(desktopID); err != nil {
		return profiles.Desktop{}, err
	}
	return p.store.PopOutLeaf(desktopID, tileID, frame)
}

func (p ProfileStore) BringBackTile(desktopID, tileID string) (profiles.Desktop, error) {
	if err := p.requireDesktop(desktopID); err != nil {
		return profiles.Desktop{}, err
	}
	return p.store.BringBackLeaf(desktopID, tileID)
}

func (p ProfileStore) SetDesktopSplitRatio(desktopID, splitID string, ratio float64) (profiles.Desktop, error) {
	if err := p.requireDesktop(desktopID); err != nil {
		return profiles.Desktop{}, err
	}
	return p.store.SetDesktopSplitRatio(desktopID, splitID, ratio)
}

func (p ProfileStore) MoveTileInStack(desktopID, tileID string, down bool) (profiles.Desktop, error) {
	if err := p.requireDesktop(desktopID); err != nil {
		return profiles.Desktop{}, err
	}
	return p.store.MoveLeafInStack(desktopID, tileID, down)
}

func (p ProfileStore) MoveTile(request LeafMoveRequest) (LeafMove, error) {
	if err := p.requireDesktop(request.SourceDesktopID); err != nil {
		return LeafMove{}, err
	}
	if err := p.requireDesktop(request.TargetDesktopID); err != nil {
		return LeafMove{}, err
	}
	return p.store.MoveLeaf(request)
}

func (p ProfileStore) MoveTileGroup(request LeafMoveRequest, dispatchers map[protocol.SessionID]protocol.SessionID) (LeafMove, error) {
	if err := p.requireDesktop(request.SourceDesktopID); err != nil {
		return LeafMove{}, err
	}
	if err := p.requireDesktop(request.TargetDesktopID); err != nil {
		return LeafMove{}, err
	}
	return p.store.MoveLeafGroup(request, dispatchers)
}

func (p ProfileStore) LaunchDesktopItems() ([]LaunchDesktopItem, error) {
	if !p.valid() {
		return nil, ErrProfileRequired
	}
	return p.store.LaunchDesktopItems(p.profileID)
}

func (p ProfileStore) LaunchDesktopItem(kind, id string) (LaunchDesktopItem, error) {
	if !p.valid() {
		return LaunchDesktopItem{}, ErrProfileRequired
	}
	item, err := p.store.LaunchDesktopItem(kind, id)
	if err != nil {
		return LaunchDesktopItem{}, err
	}
	if item.ProfileID != p.profileID {
		return LaunchDesktopItem{}, profiles.Errorf(profiles.CodeCrossProfile, "%s %s belongs to another profile", kind, id)
	}
	return item, nil
}

func (p ProfileStore) LaunchDesktopChoices(kind, id string) (LaunchDesktopItem, []profiles.Desktop, error) {
	if !p.valid() {
		return LaunchDesktopItem{}, nil, ErrProfileRequired
	}
	item, desktops, err := p.store.LaunchDesktopChoices(kind, id)
	if err != nil {
		return LaunchDesktopItem{}, nil, err
	}
	if item.ProfileID != p.profileID {
		return LaunchDesktopItem{}, nil, profiles.Errorf(profiles.CodeCrossProfile, "%s %s belongs to another profile", kind, id)
	}
	return item, desktops, nil
}

func (p ProfileStore) requireLaunchDesktop(currentDesktopID string, setting LaunchDesktopSetting) error {
	if !p.valid() {
		return ErrProfileRequired
	}
	if setting.Own || strings.TrimSpace(setting.DesktopName) != "" {
		return nil
	}
	id := strings.TrimSpace(setting.DesktopID)
	if id == "" || id == currentDesktopID {
		return nil
	}
	return p.requireDesktop(id)
}

func (p ProfileStore) SetLaunchDesktop(kind, id string, setting LaunchDesktopSetting, facts ...BusEvent) error {
	item, err := p.LaunchDesktopItem(kind, id)
	if err != nil {
		return err
	}
	if err := p.requireLaunchDesktop(item.DesktopID, setting); err != nil {
		return err
	}
	return p.store.SetLaunchDesktop(kind, id, setting, facts...)
}

func (p ProfileStore) GetAsk(id string) (Ask, error) {
	if !p.valid() {
		return Ask{}, ErrProfileRequired
	}
	ask, err := p.store.GetAsk(id)
	if err != nil {
		return Ask{}, err
	}
	if err := p.requireAsk(ask); err != nil {
		return Ask{}, err
	}
	return ask, nil
}

func (p ProfileStore) GetOpenAsk(id string) (Ask, error) {
	if !p.valid() {
		return Ask{}, ErrProfileRequired
	}
	ask, err := p.store.GetOpenAsk(id)
	if err != nil {
		return Ask{}, err
	}
	if err := p.requireAsk(ask); err != nil {
		return Ask{}, err
	}
	return ask, nil
}

func (p ProfileStore) OpenAsksFrom(session protocol.SessionID) ([]Ask, error) {
	if err := p.requireSession(session); err != nil {
		return nil, err
	}
	return p.store.OpenAsksFrom(session)
}

func (p ProfileStore) AskCommandRuns(askID string) ([]AskCommandRun, error) {
	if _, err := p.GetAsk(askID); err != nil {
		return nil, err
	}
	return p.store.AskCommandRuns(askID)
}

func (p ProfileStore) SaveAskDraft(id string, draft protocol.AskDraft, at time.Time) error {
	if _, err := p.GetOpenAsk(id); err != nil {
		return err
	}
	return p.store.SaveAskDraft(id, draft, at)
}

func (p ProfileStore) ReplyToAsk(id string, reply protocol.AskReply, answer *inbox.Item, at time.Time, facts ...BusEvent) error {
	if _, err := p.GetOpenAsk(id); err != nil {
		return err
	}
	return p.store.ReplyToAsk(p.profileID, id, reply, answer, at, facts...)
}

func (p ProfileStore) ReplyToAskWithNote(id string, reply protocol.AskReply, answer *inbox.Item, note DocumentWrite, fact BusEvent, events []BusEvent, now time.Time, extra ...BusEvent) (DocumentWriteResult, []int64, error) {
	if _, err := p.GetOpenAsk(id); err != nil {
		return DocumentWriteResult{}, nil, err
	}
	return p.store.ReplyToAskWithNote(p.profileID, id, reply, answer, note, fact, events, now, extra...)
}

func (p ProfileStore) CloseAsk(id string, facts ...BusEvent) error {
	if _, err := p.GetOpenAsk(id); err != nil {
		return err
	}
	return p.store.CloseAsk(id, facts...)
}

func (p ProfileStore) AmendAsk(id string, amendment AskAmendment, facts ...BusEvent) error {
	if _, err := p.GetOpenAsk(id); err != nil {
		return err
	}
	return p.store.AmendAsk(id, amendment, facts...)
}

func (p ProfileStore) OpenWaitsTendedBy(tender who.Party) ([]string, error) {
	if !p.valid() {
		return nil, ErrProfileRequired
	}
	return p.store.OpenWaitsTendedBy(p.profileID, tender)
}

func (p ProfileStore) ListAutomationDefinitions() ([]AutomationDefinition, error) {
	if !p.valid() {
		return nil, ErrProfileRequired
	}
	all, err := p.store.ListAutomationDefinitions()
	if err != nil {
		return nil, err
	}
	out := make([]AutomationDefinition, 0, len(all))
	for _, def := range all {
		if def.ProfileID == p.profileID {
			out = append(out, def)
		}
	}
	return out, nil
}

func (p ProfileStore) GetAutomationDefinition(id int) (*AutomationDefinition, error) {
	if !p.valid() {
		return nil, ErrProfileRequired
	}
	def, err := p.store.GetAutomationDefinition(id)
	if err != nil || def == nil {
		return nil, err
	}
	if def.ProfileID != p.profileID {
		return nil, nil
	}
	return def, nil
}

func (p ProfileStore) GetAutomationDefinitionIncludingDeleted(id int) (*AutomationDefinition, error) {
	if !p.valid() {
		return nil, ErrProfileRequired
	}
	def, err := p.store.GetAutomationDefinitionIncludingDeleted(id)
	if err != nil || def == nil {
		return nil, err
	}
	if def.ProfileID != p.profileID {
		return nil, nil
	}
	return def, nil
}

func (p ProfileStore) UpsertAutomationDefinition(id int, name, specJSON string, now time.Time) (*AutomationDefinition, error) {
	if !p.valid() {
		return nil, ErrProfileRequired
	}
	if id != 0 {
		existing, err := p.store.GetAutomationDefinitionIncludingDeleted(id)
		if err != nil {
			return nil, err
		}
		if existing != nil && existing.ProfileID != p.profileID {
			return nil, profiles.Errorf(profiles.CodeCrossProfile, "automation %d belongs to another profile", id)
		}
	}
	return p.store.UpsertAutomationDefinition(id, name, specJSON, p.profileID, now)
}

func (p ProfileStore) UpsertAutomationDefinitionWithLaunch(id int, name, specJSON string, now time.Time, launch *LaunchDesktopSetting, restore bool, changedFact ...string) (*AutomationDefinition, error) {
	if !p.valid() {
		return nil, ErrProfileRequired
	}
	if id != 0 {
		existing, err := p.store.GetAutomationDefinitionIncludingDeleted(id)
		if err != nil {
			return nil, err
		}
		if existing != nil && existing.ProfileID != p.profileID {
			return nil, profiles.Errorf(profiles.CodeCrossProfile, "automation %d belongs to another profile", id)
		}
	}
	if launch != nil {
		currentDesktopID := ""
		if id != 0 {
			if item, itemErr := p.LaunchDesktopItem("automation", strconv.Itoa(id)); itemErr == nil {
				currentDesktopID = item.DesktopID
			}
		}
		if err := p.requireLaunchDesktop(currentDesktopID, *launch); err != nil {
			return nil, err
		}
	}
	return p.store.UpsertAutomationDefinitionWithLaunch(id, name, specJSON, p.profileID, now, launch, restore, changedFact...)
}

func (p ProfileStore) SetAutomationEnabled(id int, enabled bool, now time.Time, facts ...BusEvent) (*AutomationDefinition, bool, error) {
	if !p.valid() {
		return nil, false, ErrProfileRequired
	}
	existing, err := p.store.GetAutomationDefinition(id)
	if err != nil || existing == nil {
		return nil, false, err
	}
	if existing.ProfileID != p.profileID {
		return nil, false, profiles.Errorf(profiles.CodeCrossProfile, "automation %d belongs to another profile", id)
	}
	return p.store.SetAutomationEnabled(id, enabled, now, facts...)
}

func (p ProfileStore) DeleteAutomationDefinition(id int, now time.Time, facts ...BusEvent) error {
	if !p.valid() {
		return ErrProfileRequired
	}
	existing, err := p.store.GetAutomationDefinition(id)
	if err != nil || existing == nil {
		return err
	}
	if existing.ProfileID != p.profileID {
		return profiles.Errorf(profiles.CodeCrossProfile, "automation %d belongs to another profile", id)
	}
	return p.store.DeleteAutomationDefinition(id, now, facts...)
}

func (p ProfileStore) ListAutomationRuns(definitionID int) ([]AutomationRun, error) {
	def, err := p.GetAutomationDefinitionIncludingDeleted(definitionID)
	if err != nil || def == nil {
		return nil, err
	}
	return p.store.ListAutomationRuns(definitionID)
}

func (p ProfileStore) ListAutomationRunsWithOccurrenceKeys(definitionID int, limit int) ([]AutomationRunWithOccurrenceKey, error) {
	def, err := p.GetAutomationDefinitionIncludingDeleted(definitionID)
	if err != nil || def == nil {
		return nil, err
	}
	return p.store.ListAutomationRunsWithOccurrenceKeys(definitionID, limit)
}

func (p ProfileStore) GetAutomationRun(id string) (*AutomationRun, error) {
	if !p.valid() {
		return nil, ErrProfileRequired
	}
	run, err := p.store.GetAutomationRun(id)
	if err != nil || run == nil {
		return nil, err
	}
	if run.ProfileID != p.profileID {
		return nil, nil
	}
	return run, nil
}

func (p ProfileStore) GetAutomationProvenanceRecord(runID string) (*AutomationProvenanceRecord, error) {
	run, err := p.GetAutomationRun(runID)
	if err != nil || run == nil {
		return nil, err
	}
	return p.store.GetAutomationProvenanceRecord(runID)
}

func (p ProfileStore) GetAutomationGuardCheck(definitionID int) (*AutomationGuardCheck, error) {
	def, err := p.GetAutomationDefinition(definitionID)
	if err != nil || def == nil {
		return nil, err
	}
	return p.store.GetAutomationGuardCheck(definitionID)
}

func (p ProfileStore) GetAutomationScheduleCursor(definitionID int) (time.Time, bool, error) {
	def, err := p.GetAutomationDefinition(definitionID)
	if err != nil || def == nil {
		return time.Time{}, false, err
	}
	return p.store.GetAutomationScheduleCursor(definitionID)
}

func (p ProfileStore) CrewIdentities() (map[string]CrewIdentity, error) {
	if !p.valid() {
		return nil, ErrProfileRequired
	}
	all, err := p.store.CrewIdentities()
	if err != nil {
		return nil, err
	}
	out := make(map[string]CrewIdentity, len(all))
	for key, identity := range all {
		if identity.ProfileID == p.profileID {
			out[key] = identity
		}
	}
	return out, nil
}

func (p ProfileStore) EnsureCrewMember(key string) (CrewIdentity, error) {
	if !p.valid() {
		return CrewIdentity{}, ErrProfileRequired
	}
	return p.store.EnsureCrewMember(key, p.profileID)
}

func (p ProfileStore) CreateCrewMember(identity CrewIdentity) error {
	if !p.valid() {
		return ErrProfileRequired
	}
	identity.ProfileID = p.profileID
	return p.store.CreateCrewMember(identity)
}

func (p ProfileStore) CreateChiefMember(key string) error {
	if !p.valid() {
		return ErrProfileRequired
	}
	return p.store.CreateChiefMember(p.profileID, key)
}

func (p ProfileStore) RecordFileActivity(activity FileActivity) {
	if !p.valid() {
		return
	}
	activity.ProfileID = p.profileID
	p.store.RecordFileActivity(activity)
}

func (p ProfileStore) CatchUpFileActivity(activity FileActivity) {
	if !p.valid() {
		return
	}
	activity.ProfileID = p.profileID
	p.store.CatchUpFileActivity(activity)
}

func (p ProfileStore) GetRecentFiles() []protocol.FileActivity {
	if !p.valid() {
		return nil
	}
	return p.store.GetRecentFiles(p.profileID)
}

func (p ProfileStore) DeleteFileActivity(host string, paths ...string) {
	if !p.valid() {
		return
	}
	p.store.DeleteFileActivity(p.profileID, host, paths...)
}

func (p ProfileStore) UpsertRecentLocation(host, path, repoRoot string) {
	if !p.valid() {
		return
	}
	p.store.UpsertRecentLocation(p.profileID, host, path, repoRoot)
}

func (p ProfileStore) GetRecentLocations(limit int, homeOnly bool) []*protocol.RecentLocation {
	if !p.valid() {
		return nil
	}
	return p.store.GetRecentLocations(p.profileID, limit, homeOnly)
}

func (p ProfileStore) RecordCommandUsage(commandID string) error {
	if !p.valid() {
		return ErrProfileRequired
	}
	return p.store.RecordCommandUsage(p.profileID, commandID)
}

func (p ProfileStore) GetCommandUsage() ([]CommandUsage, error) {
	if !p.valid() {
		return nil, ErrProfileRequired
	}
	return p.store.GetCommandUsage(p.profileID)
}

func (p ProfileStore) AddModelCall(reportID string, call protocol.ModelCall) (bool, error) {
	if !p.valid() {
		return false, ErrProfileRequired
	}
	return p.store.AddModelCall(p.profileID, reportID, call)
}

func (p ProfileStore) ModelCalls(filter ModelCallFilter) ([]protocol.ModelCall, error) {
	if !p.valid() {
		return nil, ErrProfileRequired
	}
	return p.store.ModelCalls(p.profileID, filter)
}

func (p ProfileStore) TaskCosts(since time.Time) ([]protocol.TaskCost, error) {
	if !p.valid() {
		return nil, ErrProfileRequired
	}
	return p.store.TaskCosts(p.profileID, since)
}

func (p ProfileStore) AddNoticeRun(reportID string, run protocol.NoticeRun) error {
	if !p.valid() {
		return ErrProfileRequired
	}
	return p.store.AddNoticeRun(p.profileID, reportID, run)
}

func (p ProfileStore) NoticeRunCost(since time.Time) (protocol.NoticeRunCost, error) {
	if !p.valid() {
		return protocol.NoticeRunCost{}, ErrProfileRequired
	}
	return p.store.NoticeRunCost(p.profileID, since)
}

func (p ProfileStore) AnalyticsRecords(stream analytics.Stream, beforeID int64, limit int) (AnalyticsPage, error) {
	if !p.valid() {
		return AnalyticsPage{}, ErrProfileRequired
	}
	return p.store.AnalyticsRecords(p.profileID, stream, beforeID, limit)
}

func (p ProfileStore) DeclinePendingUpdateRequests() error {
	if !p.valid() {
		return ErrProfileRequired
	}
	return p.store.DeclinePendingUpdateRequests(p.profileID)
}

func (p ProfileStore) PhonePairings() ([]PhonePairing, error) {
	if !p.valid() {
		return nil, ErrProfileRequired
	}
	return p.store.PhonePairingsForProfile(p.profileID)
}

func (p ProfileStore) ActivePhonePairings(now time.Time) ([]PhonePairing, error) {
	if !p.valid() {
		return nil, ErrProfileRequired
	}
	return p.store.ActivePhonePairingsForProfile(p.profileID, now)
}

func (p ProfileStore) SetPhonePairingPushPrefs(phoneID, defaultLevel string, paused bool, pausedUntil time.Time, facts ...BusEvent) (bool, error) {
	if !p.valid() {
		return false, ErrProfileRequired
	}
	return p.store.SetPhonePairingPushPrefs(phoneID, p.profileID, defaultLevel, paused, pausedUntil, facts...)
}

func (p ProfileStore) RemovePhonePairing(phoneID string, facts ...BusEvent) (bool, error) {
	if !p.valid() {
		return false, ErrProfileRequired
	}
	return p.store.RemovePhonePairing(phoneID, p.profileID, facts...)
}

func (p ProfileStore) SetPhonePushBell(bell PhonePushBell) error {
	if !p.valid() {
		return ErrProfileRequired
	}
	bell.ProfileID = p.profileID
	return p.store.SetPhonePushBell(bell)
}

func (p ProfileStore) ClearPhonePushBell(phoneID, sessionID string) (bool, error) {
	if !p.valid() {
		return false, ErrProfileRequired
	}
	return p.store.ClearPhonePushBell(p.profileID, phoneID, sessionID)
}

func (p ProfileStore) LivePhonePushBells(now time.Time) ([]PhonePushBell, error) {
	if !p.valid() {
		return nil, ErrProfileRequired
	}
	return p.store.LivePhonePushBells(p.profileID, now)
}

func (p ProfileStore) LiveSessionPhonePushBells(sessionID string, now time.Time) ([]PhonePushBell, error) {
	if !p.valid() {
		return nil, ErrProfileRequired
	}
	return p.store.LiveSessionPhonePushBells(p.profileID, sessionID, now)
}

func (p ProfileStore) Bots() ([]bot.Bot, error) {
	if !p.valid() {
		return nil, ErrProfileRequired
	}
	return p.store.Bots(p.profileID)
}

func (p ProfileStore) BotOfSession(id protocol.SessionID) (bot.Bot, bool, error) {
	if !p.valid() {
		return bot.Bot{}, false, ErrProfileRequired
	}
	b, ok, err := p.store.BotOfSession(id)
	if err != nil || !ok || b.ProfileID != p.profileID {
		return bot.Bot{}, false, err
	}
	return b, true, nil
}

func (p ProfileStore) ownsBot(id string) error {
	if !p.valid() {
		return ErrProfileRequired
	}
	all, err := p.store.AllBots()
	if err != nil {
		return err
	}
	for _, b := range all {
		if b.ID == id && b.ProfileID != p.profileID {
			return profiles.Errorf(profiles.CodeCrossProfile, "bot %s belongs to another profile", id)
		}
	}
	return nil
}

func (p ProfileStore) SetBot(id string, change BotChange, facts ...BusEvent) (BotSaved, error) {
	if err := p.ownsBot(id); err != nil {
		return BotSaved{}, err
	}
	return p.store.SetBot(id, change, facts...)
}

func (p ProfileStore) RevertBot(id, what string, only int, facts ...BusEvent) (bot.Bot, bot.Version, error) {
	if err := p.ownsBot(id); err != nil {
		return bot.Bot{}, bot.Version{}, err
	}
	return p.store.RevertBot(id, what, only, facts...)
}

func (p ProfileStore) BotVersions(id string) ([]bot.Version, error) {
	if err := p.ownsBot(id); err != nil {
		return nil, err
	}
	return p.store.BotVersions(id)
}

func (p ProfileStore) ListNotifications() ([]NotificationRecord, error) {
	if !p.valid() {
		return nil, ErrProfileRequired
	}
	return p.store.ListNotifications(p.profileID)
}

func (p ProfileStore) GetNotification(id string) (*NotificationRecord, error) {
	if !p.valid() {
		return nil, ErrProfileRequired
	}
	rec, err := p.store.GetNotification(id)
	if err != nil || rec == nil {
		return nil, err
	}
	if rec.ProfileID != p.profileID {
		return nil, nil
	}
	return rec, nil
}

func (p ProfileStore) UnreadNotificationCount() (int, error) {
	if !p.valid() {
		return 0, ErrProfileRequired
	}
	return p.store.UnreadNotificationCount(p.profileID)
}

func (p ProfileStore) UnreadCriticalNotifications() (int, string, error) {
	if !p.valid() {
		return 0, "", ErrProfileRequired
	}
	return p.store.UnreadCriticalNotifications(p.profileID)
}

func (p ProfileStore) MarkNotificationRead(id string, now time.Time, readFact ...string) (bool, error) {
	if !p.valid() {
		return false, ErrProfileRequired
	}
	return p.store.MarkNotificationRead(p.profileID, id, now, readFact...)
}

func (p ProfileStore) MarkAllNotificationsRead(now time.Time, readFact ...string) ([]string, error) {
	if !p.valid() {
		return nil, ErrProfileRequired
	}
	return p.store.MarkAllNotificationsRead(p.profileID, now, readFact...)
}

func (p ProfileStore) PairedSenders() ([]protocol.PairedSender, error) {
	if !p.valid() {
		return nil, ErrProfileRequired
	}
	return p.store.PairedSenders(p.profileID)
}

func (p ProfileStore) AddPairedSender(sender PairedSender, tokenHash string, facts ...BusEvent) error {
	if !p.valid() {
		return ErrProfileRequired
	}
	sender.ProfileID = p.profileID
	return p.store.AddPairedSender(sender, tokenHash, facts...)
}

func (p ProfileStore) PairedSenderNameTaken(name string) (bool, error) {
	if !p.valid() {
		return false, ErrProfileRequired
	}
	return p.store.PairedSenderNameTaken(p.profileID, name)
}

func (p ProfileStore) RemovePairedSender(idOrName string, facts ...BusEvent) (bool, error) {
	if !p.valid() {
		return false, ErrProfileRequired
	}
	return p.store.RemovePairedSender(p.profileID, idOrName, facts...)
}

func (p ProfileStore) Setting(key string) string {
	if !p.valid() {
		return ""
	}
	return p.store.ProfileSetting(p.profileID, key)
}

func (p ProfileStore) SetSetting(key, value string, facts ...BusEvent) error {
	if !p.valid() {
		return ErrProfileRequired
	}
	return p.store.SetProfileSetting(p.profileID, key, value, facts...)
}

func (p ProfileStore) SetSettings(changes []ProfileSettingChange, facts ...BusEvent) error {
	if !p.valid() {
		return ErrProfileRequired
	}
	return p.store.SetProfileSettings(p.profileID, changes, facts...)
}

func (p ProfileStore) ApprovalRules() ([]protocol.ApprovalRule, error) {
	if !p.valid() {
		return nil, ErrProfileRequired
	}
	return p.store.ApprovalRules(p.profileID)
}

func (p ProfileStore) ApprovalRulesInScope(session protocol.SessionID) ([]protocol.ApprovalRule, error) {
	if !p.valid() {
		return nil, ErrProfileRequired
	}
	return p.store.ApprovalRulesInScope(p.profileID, session)
}

func (p ProfileStore) KeepApprovalRules(madeIn protocol.SessionID, scope protocol.ApprovalRuleScope, tool string, patterns []string, now time.Time) ([]protocol.ApprovalRule, error) {
	if !p.valid() {
		return nil, ErrProfileRequired
	}
	return p.store.KeepApprovalRules(p.profileID, madeIn, scope, tool, patterns, now)
}

func (p ProfileStore) RevokeApprovalRule(id string) error {
	if !p.valid() {
		return ErrProfileRequired
	}
	return p.store.RevokeApprovalRule(p.profileID, id)
}

func (p ProfileStore) Vents() ([]Vent, error) {
	if !p.valid() {
		return nil, ErrProfileRequired
	}
	return p.store.Vents(p.profileID)
}

func (p ProfileStore) Vent(id string) (Vent, error) {
	if !p.valid() {
		return Vent{}, ErrProfileRequired
	}
	v, err := p.store.Vent(id)
	if err != nil {
		return Vent{}, err
	}
	if v.ProfileID != "" && v.ProfileID != p.profileID {
		return Vent{}, profiles.Errorf(profiles.CodeCrossProfile, "vent %s belongs to another profile", id)
	}
	return v, nil
}

func (p ProfileStore) DeleteDismissedVents(changedFact ...string) ([]Vent, error) {
	if !p.valid() {
		return nil, ErrProfileRequired
	}
	return p.store.DeleteDismissedVents(p.profileID, changedFact...)
}

func (p ProfileStore) SetVentDismissed(id string, dismissed bool, at time.Time, facts ...BusEvent) (bool, error) {
	if _, err := p.Vent(id); err != nil {
		return false, err
	}
	return p.store.SetVentDismissed(id, dismissed, at, facts...)
}

func (p ProfileStore) SetVentKind(id string, kind protocol.VentKind, facts ...BusEvent) (bool, error) {
	if _, err := p.Vent(id); err != nil {
		return false, err
	}
	return p.store.SetVentKind(id, kind, facts...)
}

func (p ProfileStore) SetVentPlanted(id, seedID string, facts ...BusEvent) (bool, error) {
	if _, err := p.Vent(id); err != nil {
		return false, err
	}
	return p.store.SetVentPlanted(id, seedID, facts...)
}

func (p ProfileStore) ClearVentPlanted(id, seedID string, facts ...BusEvent) (bool, error) {
	if _, err := p.Vent(id); err != nil {
		return false, err
	}
	return p.store.ClearVentPlanted(id, seedID, facts...)
}

func (p ProfileStore) QuickCaptureReplay(msg protocol.QuickCaptureSendMessage) (bool, error) {
	if !p.valid() {
		return false, ErrProfileRequired
	}
	return p.store.QuickCaptureReplay(p.profileID, msg)
}

func (p ProfileStore) SaveQuickCapture(msg protocol.QuickCaptureSendMessage, to who.Address, at time.Time) error {
	if !p.valid() {
		return ErrProfileRequired
	}
	return p.store.SaveQuickCapture(p.profileID, msg, to, at)
}

func (p ProfileStore) QuickCapture(id string) (*protocol.QuickCaptureRecord, error) {
	if !p.valid() {
		return nil, ErrProfileRequired
	}
	return p.store.QuickCapture(p.profileID, id)
}

func (p ProfileStore) QuickCaptures(limit int, cursor string) ([]protocol.QuickCaptureRecord, *string, error) {
	if !p.valid() {
		return nil, nil, ErrProfileRequired
	}
	return p.store.QuickCaptures(p.profileID, limit, cursor)
}

func (p ProfileStore) QuickCaptureDraftAssets() ([]protocol.QuickCaptureDraftAsset, error) {
	if !p.valid() {
		return nil, ErrProfileRequired
	}
	return p.store.QuickCaptureDraftAssets(p.profileID)
}

func (p ProfileStore) Attachment(id string) (*StoredAttachment, error) {
	if !p.valid() {
		return nil, ErrProfileRequired
	}
	a, err := p.store.Attachment(id)
	if err != nil || a == nil {
		return nil, err
	}
	if a.ProfileID != p.profileID {
		return nil, profiles.Errorf(profiles.CodeCrossProfile, "attachment %s belongs to another owner", id)
	}
	return a, nil
}

func (p ProfileStore) SaveAttachment(a StoredAttachment) error {
	if !p.valid() {
		return ErrProfileRequired
	}
	a.ProfileID = p.profileID
	return p.store.SaveAttachment(a)
}

func (p ProfileStore) AttachmentsOwnedBy(owner protocol.AttachmentOwner) ([]StoredAttachment, error) {
	if !p.valid() {
		return nil, ErrProfileRequired
	}
	return p.store.AttachmentsOwnedBy(p.profileID, owner)
}

func (p ProfileStore) OwnedAttachments(owner protocol.AttachmentOwner) ([]protocol.Attachment, error) {
	if !p.valid() {
		return nil, ErrProfileRequired
	}
	return p.store.OwnedAttachments(p.profileID, owner)
}

func (p ProfileStore) LiveArtifact(owner ArtifactOwner, name string) (Artifact, error) {
	if !p.valid() {
		return Artifact{}, ErrProfileRequired
	}
	return p.store.LiveArtifact(p.profileID, owner, name)
}

func (p ProfileStore) LiveArtifacts() ([]Artifact, error) {
	if !p.valid() {
		return nil, ErrProfileRequired
	}
	return p.store.LiveArtifacts(p.profileID)
}

func (p ProfileStore) Artifact(id string) (Artifact, error) {
	if !p.valid() {
		return Artifact{}, ErrProfileRequired
	}
	a, err := p.store.Artifact(id)
	if err != nil {
		return Artifact{}, err
	}
	if a.ProfileID != "" && a.ProfileID != p.profileID {
		return Artifact{}, profiles.Errorf(profiles.CodeCrossProfile, "artifact %s belongs to another profile", id)
	}
	return a, nil
}

func (p ProfileStore) ViewAnswers(view HostPath) (protocol.ViewAnswers, error) {
	if !p.valid() {
		return protocol.ViewAnswers{}, ErrProfileRequired
	}
	return p.store.ViewAnswers(p.profileID, view)
}

func (p ProfileStore) SaveViewAnswer(view HostPath, answer protocol.ViewAnswer) error {
	if !p.valid() {
		return ErrProfileRequired
	}
	return p.store.SaveViewAnswer(p.profileID, view, answer)
}

func (p ProfileStore) CommitViewFiles(owner protocol.AttachmentOwner, files []protocol.Attachment) error {
	if !p.valid() {
		return ErrProfileRequired
	}
	return p.store.CommitViewFiles(p.profileID, owner, files)
}

func (p ProfileStore) RecordViewSent(view HostPath, sent protocol.ViewSent) error {
	if !p.valid() {
		return ErrProfileRequired
	}
	return p.store.RecordViewSent(p.profileID, view, sent)
}

func (p ProfileStore) StartViewCommands(view, machineID string, commands []StartedViewCommand, at time.Time) error {
	if !p.valid() {
		return ErrProfileRequired
	}
	return p.store.StartViewCommands(p.profileID, view, machineID, commands, at)
}

func (p ProfileStore) StartedViewCommands(view, machineID string) ([]StartedViewCommand, error) {
	if !p.valid() {
		return nil, ErrProfileRequired
	}
	return p.store.StartedViewCommands(p.profileID, view, machineID)
}

func (p ProfileStore) KeptView(name string) (KeptView, bool, error) {
	if !p.valid() {
		return KeptView{}, false, ErrProfileRequired
	}
	return p.store.KeptView(p.profileID, name)
}

func (p ProfileStore) KeptViews() ([]KeptView, error) {
	if !p.valid() {
		return nil, ErrProfileRequired
	}
	return p.store.KeptViews(p.profileID)
}

func (p ProfileStore) KeepView(name, machineID string, version ViewVersion, files map[string][]byte) error {
	if !p.valid() {
		return ErrProfileRequired
	}
	return p.store.KeepView(p.profileID, name, machineID, version, files)
}

func (p ProfileStore) OverrideView(name, machineID, plugin string, shipped ViewVersion, shippedFiles map[string][]byte, edited ViewVersion, editedFiles map[string][]byte) error {
	if !p.valid() {
		return ErrProfileRequired
	}
	return p.store.OverrideView(p.profileID, name, machineID, plugin, shipped, shippedFiles, edited, editedFiles)
}

func (p ProfileStore) SaveViewVersion(name string, after int, machineID string, version ViewVersion, files map[string][]byte) (int, error) {
	if !p.valid() {
		return 0, ErrProfileRequired
	}
	return p.store.SaveViewVersion(p.profileID, name, after, machineID, version, files)
}

func (p ProfileStore) SaveFollowedViewVersion(name string, after int, folder, machineID string, version ViewVersion, files map[string][]byte) (int, error) {
	if !p.valid() {
		return 0, ErrProfileRequired
	}
	return p.store.SaveFollowedViewVersion(p.profileID, name, after, folder, machineID, version, files)
}

func (p ProfileStore) SetViewFollows(name, folder string) error {
	if !p.valid() {
		return ErrProfileRequired
	}
	return p.store.SetViewFollows(p.profileID, name, folder)
}

func (p ProfileStore) RenameView(from, to string) error {
	if !p.valid() {
		return ErrProfileRequired
	}
	return p.store.RenameView(p.profileID, from, to)
}

func (p ProfileStore) ViewVersions(name string) ([]ViewVersion, error) {
	if !p.valid() {
		return nil, ErrProfileRequired
	}
	return p.store.ViewVersions(p.profileID, name)
}

func (p ProfileStore) ViewFile(name string, version int, file string) ([]byte, error) {
	if !p.valid() {
		return nil, ErrProfileRequired
	}
	return p.store.ViewFile(p.profileID, name, version, file)
}

func (p ProfileStore) ViewFiles(name string, version int) (map[string][]byte, error) {
	if !p.valid() {
		return nil, ErrProfileRequired
	}
	return p.store.ViewFiles(p.profileID, name, version)
}

func (p ProfileStore) SetViewFolder(name, host, folder string, version int) error {
	if !p.valid() {
		return ErrProfileRequired
	}
	return p.store.SetViewFolder(p.profileID, name, host, folder, version)
}

func (p ProfileStore) AttnDocSidecar(docKey string) (AttnDocSidecarRow, bool, error) {
	if !p.valid() {
		return AttnDocSidecarRow{}, false, ErrProfileRequired
	}
	return p.store.AttnDocSidecar(p.profileID, docKey)
}

func (p ProfileStore) SaveAttnDocSidecar(docKey string, rev int, state json.RawMessage) error {
	if !p.valid() {
		return ErrProfileRequired
	}
	return p.store.SaveAttnDocSidecar(p.profileID, docKey, rev, state)
}

func (p ProfileStore) AppendAttnDocSidecarOp(docKey string, op AttnDocSidecarOp, state json.RawMessage) error {
	if !p.valid() {
		return ErrProfileRequired
	}
	return p.store.AppendAttnDocSidecarOp(p.profileID, docKey, op, state)
}

func (p ProfileStore) AttnDocSidecarOpsSince(docKey string, sinceRev int) ([]AttnDocSidecarOp, error) {
	if !p.valid() {
		return nil, ErrProfileRequired
	}
	return p.store.AttnDocSidecarOpsSince(p.profileID, docKey, sinceRev)
}

func (p ProfileStore) FindAttnDocSidecarOpByID(docKey, opID string) (AttnDocSidecarOp, bool, error) {
	if !p.valid() {
		return AttnDocSidecarOp{}, false, ErrProfileRequired
	}
	return p.store.FindAttnDocSidecarOpByID(p.profileID, docKey, opID)
}

func (p ProfileStore) DeleteAttnDocSidecar(docKey string) error {
	if !p.valid() {
		return ErrProfileRequired
	}
	return p.store.DeleteAttnDocSidecar(p.profileID, docKey)
}

func (p ProfileStore) ModuleCommandRun(runID string) (ModuleCommandRun, bool, error) {
	if !p.valid() {
		return ModuleCommandRun{}, false, ErrProfileRequired
	}
	return p.store.ModuleCommandRun(p.profileID, runID)
}

func (p ProfileStore) EndModuleCommandRun(runID string, outcome protocol.ModuleCommandOutcome, reason string, result json.RawMessage, at time.Time) error {
	if !p.valid() {
		return ErrProfileRequired
	}
	return p.store.EndModuleCommandRun(p.profileID, runID, outcome, reason, result, at)
}

func (p ProfileStore) SavedCheckouts(mainRepo string) ([]SavedCheckout, error) {
	if !p.valid() {
		return nil, ErrProfileRequired
	}
	rows, err := p.store.SavedCheckouts(mainRepo)
	if err != nil {
		return nil, err
	}
	out := make([]SavedCheckout, 0, len(rows))
	for _, row := range rows {
		if row.Owner == "" || row.Owner == p.profileID {
			out = append(out, row)
		}
	}
	return out, nil
}

func (p ProfileStore) SavedCheckoutsFor(mainRepo, path, branch string) ([]SavedCheckout, error) {
	if !p.valid() {
		return nil, ErrProfileRequired
	}
	rows, err := p.store.SavedCheckoutsFor(mainRepo, path, branch)
	if err != nil {
		return nil, err
	}
	out := make([]SavedCheckout, 0, len(rows))
	for _, row := range rows {
		if row.Owner == "" || row.Owner == p.profileID {
			out = append(out, row)
		}
	}
	return out, nil
}

func (p ProfileStore) DelegationOperation(id string) (*DelegationOperationRecord, error) {
	if !p.valid() {
		return nil, ErrProfileRequired
	}
	rec, err := p.store.GetDelegationOperation(id)
	if err != nil || rec == nil {
		return nil, err
	}
	owner := ""
	if rec.RequestJSON != "" {
		var req protocol.DelegateMessage
		if json.Unmarshal([]byte(rec.RequestJSON), &req) == nil {
			owner = strings.TrimSpace(protocol.Deref(req.ProfileID))
		}
	}
	if owner == "" && rec.Operation.SessionID != "" {
		if session := p.store.Get(rec.Operation.SessionID); session != nil {
			owner = session.ProfileID
		} else if pid, pidErr := p.store.SessionProfileID(rec.Operation.SessionID); pidErr == nil {
			owner = pid
		}
	}
	if owner == "" && rec.ChiefSessionID != "" {
		if session := p.store.Get(rec.ChiefSessionID); session != nil {
			owner = session.ProfileID
		} else if pid, pidErr := p.store.SessionProfileID(rec.ChiefSessionID); pidErr == nil {
			owner = pid
		}
	}
	if owner != "" && owner != p.profileID {
		return nil, nil
	}
	return rec, nil
}

func (p ProfileStore) SetDelegationSessionRouting(operationID string, sessionID protocol.SessionID, routing string) error {
	rec, err := p.DelegationOperation(operationID)
	if err != nil {
		return err
	}
	if rec == nil || rec.Operation.SessionID != sessionID {
		return profiles.Errorf(profiles.CodeCrossProfile, "delegation %s belongs to another profile", operationID)
	}
	return p.store.SetSessionRouting(sessionID, routing)
}
