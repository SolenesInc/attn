package ask

import (
	"strings"

	"github.com/yuin/goldmark/ast"
	"github.com/yuin/goldmark/text"
	"github.com/yuin/goldmark/util"
)

// LinkTargets are the targets of the links and images in markdown, as written.
func LinkTargets(markdown string) []string {
	source := []byte(strings.ReplaceAll(markdown, "\r\n", "\n"))
	var targets []string
	_ = ast.Walk(imageMarkdown.Parse(text.NewReader(source)), func(node ast.Node, entering bool) (ast.WalkStatus, error) {
		if link, ok := node.(*ast.Link); ok && entering {
			targets = append(targets, writtenTarget(link.Destination))
		}
		return ast.WalkContinue, nil
	})
	for _, image := range imageTargets(string(source)) {
		targets = append(targets, image.src)
	}
	return targets
}

func writtenTarget(destination []byte) string {
	return string(util.ResolveEntityNames(util.ResolveNumericReferences(util.UnescapePunctuations(destination))))
}
