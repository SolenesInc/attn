package surface

import _ "embed"

//go:embed reference.md
var reference string

//go:embed guide.md
var guide string

// Reference is the kinds of node attn draws, with their props and events, as a program's author
// reads them.
func Reference() string {
	return reference
}

// Guide is the guide for agents and scripts that open a surface outside a module.
func Guide() string {
	return guide + "\n" + reference
}
