package viewlang

import (
	"embed"
	"io/fs"
	"sync"

	"github.com/victorarias/attn/internal/viewlang/catalog"
)

//go:embed testdata/v1/views/*.md
var fixtures embed.FS

var reference = sync.OnceValues(func() (catalog.Reference, error) {
	examples, err := fs.Sub(fixtures, "testdata/v1/views")
	if err != nil {
		return catalog.Reference{}, err
	}
	return catalog.NewReference(examples)
})

// Reference is what agents read about the view language, as view_guide
// serves it.
func Reference() (catalog.Reference, error) { return reference() }
