package daemon

import (
	"cmp"
	"strings"
	"unicode"
	"unicode/utf8"

	"github.com/victorarias/attn/internal/ask"
	"github.com/victorarias/attn/internal/garden"
	"github.com/victorarias/attn/internal/protocol"
)

type moduleFacts struct {
	profileID string
	sessions  []protocol.Session
	harnesses []protocol.Harness
	crew      []protocol.CrewMember
	asks      []protocol.Ask
	seeds     []protocol.Seed
}

func openWait(seed protocol.Seed) *protocol.SeedWaitView {
	if seed.Wait == nil || seed.Wait.Ended != nil || seed.Status != garden.StatusGrowing {
		return nil
	}
	return seed.Wait
}

func waitConditions(wait *protocol.SeedWaitView) string {
	var awaited []string
	for _, pr := range wait.PullRequests {
		awaited = append(awaited, "PR "+pullRequestNumber(pr.PRID))
	}
	for _, c := range wait.Conditions {
		if c.Kind == protocol.SeedWaitConditionKindSeedCloses {
			awaited = append(awaited, c.Target+" closes")
		}
	}
	return strings.Join(awaited, " · ")
}

func (f *moduleFacts) waiterName(seed protocol.Seed) string {
	switch wait := seed.Wait; {
	case wait.Tender != nil && wait.Tender.Label != "":
		return wait.Tender.Label
	case wait.Tender != nil:
		return f.harnessName(wait.Tender.Agent)
	case seed.Tender == nil:
		return seed.ID
	}
	if id := protocol.Deref(seed.Tender.SessionID); id != "" {
		for i := range f.sessions {
			if f.sessions[i].ID == id {
				return f.displayName(&f.sessions[i])
			}
		}
	}
	return seed.Tender.Name
}

func pullRequestNumber(id string) string {
	if at := strings.LastIndex(id, "#"); at >= 0 {
		return id[at:]
	}
	return id
}

func (f *moduleFacts) displayName(s *protocol.Session) string {
	if s.Label != "" {
		return s.Label
	}
	if title := protocol.Deref(s.Title); title != "" {
		return title
	}
	return f.harnessName(s.Agent)
}

func (f *moduleFacts) harnessName(id string) string {
	id = strings.ToLower(strings.TrimSpace(id))
	if id == "" {
		return "Unknown harness"
	}
	for _, h := range f.harnesses {
		if strings.ToLower(strings.TrimSpace(h.ID)) == id {
			if name := strings.TrimSpace(h.Name); name != "" {
				return name
			}
		}
	}
	words := strings.FieldsFunc(id, func(r rune) bool { return r == '-' || r == '_' || r == ' ' })
	for i, word := range words {
		words[i] = capitalized(word)
	}
	return strings.Join(words, " ")
}

func capitalized(word string) string {
	first, size := utf8.DecodeRuneInString(word)
	if size == 0 {
		return word
	}
	return string(unicode.ToUpper(first)) + word[size:]
}

func (f *moduleFacts) askHolder(a *protocol.Ask) *protocol.Session {
	for i := range f.sessions {
		if f.askBelongsTo(a, &f.sessions[i]) {
			return &f.sessions[i]
		}
	}
	return nil
}

func (f *moduleFacts) askBelongsTo(a *protocol.Ask, s *protocol.Session) bool {
	if seedID := protocol.Deref(a.SeedID); seedID != "" {
		seed := f.seed(seedID)
		if seed == nil {
			return protocol.Deref(s.SeedID) == seedID
		}
		if seed.Tender == nil {
			return a.SessionID == s.ID && !ask.AwaitsAnswer(a.Parts)
		}
		member := protocol.Deref(s.CrewMember)
		return (member != "" && string(seed.Tender.Ref) == "member:"+member) || protocol.Deref(seed.Tender.SessionID) == s.ID
	}
	if member := protocol.Deref(a.CrewMember); member != "" {
		return protocol.Deref(s.CrewMember) == member
	}
	return a.SessionID == s.ID
}

func (f *moduleFacts) seed(id string) *protocol.Seed {
	for i := range f.seeds {
		if f.seeds[i].ID == id {
			return &f.seeds[i]
		}
	}
	return nil
}

func (f *moduleFacts) chief() *protocol.CrewMember {
	for i := range f.crew {
		if protocol.Deref(f.crew[i].Chief) && f.crew[i].ProfileID == f.profileID {
			return &f.crew[i]
		}
	}
	return nil
}

func (f *moduleFacts) askFrom(a *protocol.Ask, holder *protocol.Session) string {
	if holder != nil && protocol.Deref(holder.ChiefOfStaff) {
		return "Chief"
	}
	if member := protocol.Deref(a.CrewMember); member != "" {
		name := crewDisplayName(member)
		if holder == nil {
			return name + " (between sessions)"
		}
		return name
	}
	if holder == nil {
		if tender := f.waitingTender(a); tender != nil {
			name := tender.Label
			if name == "" {
				name = f.harnessName(tender.Agent)
			}
			return name + " · waiting"
		}
	}
	switch seedID := protocol.Deref(a.SeedID); {
	case holder != nil:
		return f.displayName(holder)
	case seedID != "":
		return "waiting for the next tender of " + cmp.Or(protocol.Deref(a.SeedTitle), seedID)
	}
	return "Closed agent"
}

func (f *moduleFacts) waitingTender(a *protocol.Ask) *protocol.WaitTender {
	seed := f.seed(protocol.Deref(a.SeedID))
	if seed == nil || seed.Wait == nil || seed.Wait.Ended != nil {
		return nil
	}
	return seed.Wait.Tender
}

func crewDisplayName(id string) string {
	id = strings.TrimSpace(id)
	if id == "attn" {
		return id
	}
	return capitalized(id)
}
