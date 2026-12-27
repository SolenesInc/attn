package ask

import (
	"github.com/yuin/goldmark/util"
)

func writtenTarget(destination []byte) string {
	return string(util.ResolveEntityNames(util.ResolveNumericReferences(util.UnescapePunctuations(destination))))
}
