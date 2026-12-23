package ask_test

import (
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/ask"
	"github.com/victorarias/attn/internal/machinename"
	"github.com/victorarias/attn/internal/protocol"
)

func TestALinkToALineOfAFileNamesTheFileOnTheAsksMachine(t *testing.T) {
	t.Parallel()
	machines := []machinename.Machine{{Home: true}, {ID: "h-1", Name: "linuxbox"}}
	place := ask.Place{Host: "h-1", BaseDir: "/shop"}
	for written, file := range map[string]string{
		"store.go":              "/shop/store.go",
		"store.go:141":          "/shop/store.go",
		"store.go:141:7":        "/shop/store.go",
		"src/store.go:141":      "/shop/src/store.go",
		"linuxbox:/tmp/a.go:12": "/tmp/a.go",
		"localhost:3000":        "",
		"tel:5551234":           "",
		"mailto:a@b.co":         "",
		"https://b.co/a.go:12":  "",
	} {
		found, err := ask.References("See [it]("+written+").", machines, place)
		if err != nil {
			t.Errorf("%s: %v", written, err)
			continue
		}
		if file == "" {
			if len(found) != 0 {
				t.Errorf("%s is named as a file: %+v", written, found)
			}
			continue
		}
		if len(found) != 1 || protocol.Deref(found[0].Host) != "h-1" || found[0].Text != written || !strings.HasPrefix(found[0].Path, file) {
			t.Errorf("%s names %+v, want %s on h-1", written, found, file)
		}
	}
}
