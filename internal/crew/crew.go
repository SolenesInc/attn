package crew

import (
	"errors"
	"fmt"
	"regexp"
	"strings"
	"sync"
)

const HomesDirName = "crew"

const CharterFileName = "CHARTER.md"

const ChiefAlias = "chief"

const MaxIDChars = 40

const DaemonID = "attn"

const MaxNameChars = 40

const KeyRefPrefix = "member:"

var namePattern = sync.OnceValue(func() *regexp.Regexp {
	return regexp.MustCompile(`^[A-Za-z][A-Za-z0-9-]*$`)
})

var idShapedName = sync.OnceValue(func() *regexp.Regexp {
	return regexp.MustCompile(`^[A-Za-z]-[A-Za-z0-9]{6}$`)
})

func ValidateName(name string) error {
	if name == "" {
		return errors.New("a crew member name is required")
	}
	if len(name) > MaxNameChars {
		return fmt.Errorf("%q is too long: a crew member name's limit is %d characters, asked for %d", name, MaxNameChars, len(name))
	}
	if !namePattern().MatchString(name) {
		return fmt.Errorf("%q is not a crew member name: letters, digits and - only, starting with a letter", name)
	}
	switch strings.ToLower(name) {
	case ChiefAlias, DaemonID, "user", "you":
		return fmt.Errorf("%q is reserved; attn uses it to address someone else", name)
	}
	if idShapedName().MatchString(name) {
		return fmt.Errorf("%q looks like an ID; choose a name that does not", name)
	}
	return nil
}
