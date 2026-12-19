package botmemspike

import (
	"encoding/json"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"regexp"
	"strings"
	"time"
)

const MaxFactChars = 500

type Fact struct {
	ID         string `json:"id"`
	Text       string `json:"text"`
	Quote      string `json:"quote,omitempty"`
	Chat       string `json:"chat,omitempty"`
	SavedAt    string `json:"saved_at,omitempty"`
	Replaces   string `json:"replaces,omitempty"`
	ReplacedBy string `json:"replaced_by,omitempty"`
}

type Store struct {
	Facts []Fact `json:"facts"`
}

func FactsPath(dir string) string { return filepath.Join(dir, ".bot", "facts.json") }

func StandingPath(dir string) string { return filepath.Join(dir, ".bot", "standing.md") }

func MemoryFilePath(dir string) string { return filepath.Join(dir, "MEMORY.md") }

func Load(dir string) (Store, error) {
	var s Store
	data, err := os.ReadFile(FactsPath(dir))
	if err != nil {
		return s, err
	}
	return s, json.Unmarshal(data, &s)
}

func (s Store) write(dir string) error {
	data, err := json.MarshalIndent(s, "", "  ")
	if err != nil {
		return err
	}
	tmp := FactsPath(dir) + ".tmp"
	if err := os.WriteFile(tmp, append(data, '\n'), 0o644); err != nil {
		return err
	}
	return os.Rename(tmp, FactsPath(dir))
}

func (s Store) find(id string) (int, bool) {
	for i, f := range s.Facts {
		if f.ID == id {
			return i, true
		}
	}
	return 0, false
}

type Refusal struct{ Reason, Message string }

func (r Refusal) Error() string { return r.Message }

func Save(dir, chat string, userMessages []string, text, quote, replaces string, now time.Time) (Fact, error) {
	text, quote, replaces = strings.TrimSpace(text), strings.TrimSpace(quote), strings.TrimSpace(replaces)
	s, err := Load(dir)
	if err != nil && !errors.Is(err, os.ErrNotExist) {
		return Fact{}, err
	}
	switch {
	case text == "":
		return Fact{}, Refusal{"empty-fact", "Nothing was saved. Give the fact with --fact."}
	case len([]rune(text)) > MaxFactChars:
		return Fact{}, Refusal{"too-long", fmt.Sprintf("Nothing was saved. A fact is at most %d characters; this one has %d. Save it shorter, or as several facts.", MaxFactChars, len([]rune(text)))}
	case quote == "":
		return Fact{}, Refusal{"no-quote", "Nothing was saved. Give the user's exact words the fact rests on with --quote."}
	}
	matched, ok := MatchUserExcerpt(userMessages, quote)
	if !ok {
		return Fact{}, Refusal{"quote-not-found", "Nothing was saved. The quote must match the user's words in their messages of this conversation. Copy the words again exactly from the user's message and retry."}
	}
	var old int
	if replaces != "" {
		i, found := s.find(replaces)
		if !found {
			return Fact{}, Refusal{"unknown-fact", fmt.Sprintf("Nothing was saved. There is no fact %s.", replaces)}
		}
		if by := s.Facts[i].ReplacedBy; by != "" {
			return Fact{}, Refusal{"already-replaced", fmt.Sprintf("Nothing was saved. %s is already replaced by %s. A replaced fact keeps its first replacement; replace %s instead.", replaces, by, by)}
		}
		old = i
	}
	f := Fact{ID: fmt.Sprintf("F%d", len(s.Facts)+1), Text: text, Quote: matched, Chat: chat, SavedAt: now.UTC().Format(time.RFC3339), Replaces: replaces}
	if replaces != "" {
		s.Facts[old].ReplacedBy = f.ID
	}
	s.Facts = append(s.Facts, f)
	return f, s.write(dir)
}

func Seed(dir string, texts []string) error {
	var s Store
	for i, t := range texts {
		s.Facts = append(s.Facts, Fact{ID: fmt.Sprintf("F%d", i+1), Text: t})
	}
	return s.write(dir)
}

var separators = regexp.MustCompile(`[\p{P}\s]+`)

func MatchUserExcerpt(passages []string, excerpt string) (string, bool) {
	if strings.TrimSpace(excerpt) == "" {
		return "", false
	}
	for _, p := range passages {
		if strings.Contains(p, excerpt) {
			return excerpt, true
		}
	}
	needle := separators.ReplaceAllString(excerpt, "")
	if needle == "" {
		return "", false
	}
	for _, p := range passages {
		if strings.Contains(separators.ReplaceAllString(p, ""), needle) {
			return excerpt, true
		}
	}
	return "", false
}

func Memory(dir string) string {
	if s, err := Load(dir); err == nil {
		var current []string
		for _, f := range s.Facts {
			if f.ReplacedBy != "" {
				continue
			}
			line := "- " + f.ID + ": " + f.Text
			if f.Quote != "" {
				line += fmt.Sprintf(" (the user said: %q)", f.Quote)
			}
			current = append(current, line)
		}
		if len(current) == 0 {
			return "You have saved no facts yet.\n"
		}
		return "Your current facts, each with its id:\n\n" + strings.Join(current, "\n") + "\n"
	}
	data, err := os.ReadFile(MemoryFilePath(dir))
	if err != nil || strings.TrimSpace(string(data)) == "" {
		return "MEMORY.md is empty.\n"
	}
	return "MEMORY.md:\n\n" + string(data)
}

func StartText(dir string) string {
	if dir == "" {
		return ""
	}
	standing, err := os.ReadFile(StandingPath(dir))
	if err != nil {
		return ""
	}
	return "\n\n" + strings.TrimSpace(string(standing)) + "\n\n## Your memory as this conversation started\n\n" + Memory(dir)
}
