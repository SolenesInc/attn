package bot

import (
	"crypto/rand"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"strings"
	"unicode"

	"github.com/victorarias/attn/internal/attndoc"
)

const FoldersDir = "bots"

const (
	Description  = "description"
	Instructions = "instructions"
)

type Bot struct {
	ID                  string
	ProfileID           string
	Name                string
	Description         string
	DescriptionVersion  int
	Instructions        string
	InstructionsVersion int
	Folder              string
	SessionID           string
	LastLine            string
}

type Maker string

const (
	ByBot   Maker = "bot"
	ByUser  Maker = "user"
	ByAgent Maker = "agent"
)

type Version struct {
	What         string
	Version      int
	Title        string
	Text         string
	RestoredFrom *int
	SavedAt      string
	// MadeBy is empty on a version from before attn kept its maker.
	MadeBy Maker
}

func ChangeTitle(what, before, after string) string {
	switch {
	case strings.TrimSpace(after) == "":
		return "Cleared " + what
	case strings.TrimSpace(before) != "":
		return "Updated " + what
	case what == Description:
		return "Set " + what
	}
	return "Wrote " + what
}

func RevertTitle(what string) string { return "Reverted " + what }

var ErrBadName = errors.New("bad bot name")

func idShaped(name string) bool {
	rest, ok := strings.CutPrefix(name, "b-")
	return ok && len(rest) == 6 && strings.Trim(rest, "abcdefghijklmnopqrstuvwxyz0123456789") == ""
}

func NewID() string {
	const alphabet = "abcdefghijkmnpqrstuvwxyz23456789"
	b := make([]byte, 6)
	_, _ = rand.Read(b)
	for i := range b {
		b[i] = alphabet[int(b[i])%len(alphabet)]
	}
	return "b-" + string(b)
}

func ParseName(raw string) (string, error) {
	name := strings.TrimSpace(raw)
	switch {
	case name == "":
		return "", fmt.Errorf("%w: a bot needs a name", ErrBadName)
	case strings.ContainsAny(name, "\r\n"):
		return "", fmt.Errorf("%w: %q is more than one line", ErrBadName, name)
	case idShaped(strings.ToLower(name)):
		return "", fmt.Errorf("%w: %q looks like a bot id; choose a name that does not", ErrBadName, name)
	}
	return name, nil
}

func Resolve(ref string, bots []Bot) (Bot, bool) {
	ref = strings.TrimSpace(ref)
	for _, b := range bots {
		if b.ID == ref || strings.EqualFold(b.Name, ref) {
			return b, true
		}
	}
	return Bot{}, false
}

func FolderName(name string) string {
	var out strings.Builder
	dash := false
	for _, r := range strings.ToLower(name) {
		if unicode.IsLetter(r) || unicode.IsDigit(r) {
			out.WriteRune(r)
			dash = false
			continue
		}
		if !dash && out.Len() > 0 {
			out.WriteByte('-')
			dash = true
		}
	}
	folder := strings.TrimSuffix(out.String(), "-")
	if folder == "" {
		return "bot"
	}
	return folder
}

func ReserveFolder(parent, name string) (string, error) {
	if err := os.MkdirAll(parent, 0o755); err != nil {
		return "", err
	}
	base := filepath.Join(parent, FolderName(name))
	candidate := base
	for n := 2; ; n++ {
		err := os.Mkdir(candidate, 0o755)
		if err == nil {
			return candidate, nil
		}
		if !os.IsExist(err) {
			return "", err
		}
		candidate = fmt.Sprintf("%s-%d", base, n)
	}
}

func FirstLine(message string) string {
	for _, line := range strings.Split(message, "\n") {
		if plain := strings.TrimSpace(attndoc.PlainText(attndoc.ImportMarkdown(line))); plain != "" {
			return plain
		}
	}
	return ""
}
