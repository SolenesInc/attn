package surface

import _ "embed"

//go:embed reference.md
var reference string

// Reference is the kinds of node attn draws, with their props and events, as a program's author
// reads them.
func Reference() string {
	return reference
}
