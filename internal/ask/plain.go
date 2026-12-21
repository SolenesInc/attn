package ask

import (
	"strings"

	"github.com/yuin/goldmark/ast"
	"github.com/yuin/goldmark/text"
	"github.com/yuin/goldmark/util"
)

func Plain(line string) string {
	source := []byte(line)
	document := imageMarkdown.Parse(text.NewReader(source))
	paragraph, ok := document.FirstChild().(*ast.Paragraph)
	if !ok || paragraph.NextSibling() != nil {
		return line
	}
	return words(paragraph, source)
}

func PlainParagraphs(markdown string) (paragraphs []string, onlyWords bool) {
	source := []byte(markdown)
	for block := imageMarkdown.Parse(text.NewReader(source)).FirstChild(); block != nil; block = block.NextSibling() {
		paragraph, ok := block.(*ast.Paragraph)
		if !ok || leadsAway(paragraph) {
			return nil, false
		}
		paragraphs = append(paragraphs, words(paragraph, source))
	}
	return paragraphs, true
}

func leadsAway(paragraph *ast.Paragraph) bool {
	found := false
	_ = ast.Walk(paragraph, func(node ast.Node, _ bool) (ast.WalkStatus, error) {
		switch node.(type) {
		case *ast.Link, *ast.AutoLink, *ast.Image:
			found = true
			return ast.WalkStop, nil
		}
		return ast.WalkContinue, nil
	})
	return found
}

func words(paragraph *ast.Paragraph, source []byte) string {
	var words strings.Builder
	_ = ast.Walk(paragraph, func(node ast.Node, entering bool) (ast.WalkStatus, error) {
		if !entering {
			return ast.WalkContinue, nil
		}
		switch node := node.(type) {
		case *ast.Text:
			written := node.Segment.Value(source)
			if _, inCode := node.Parent().(*ast.CodeSpan); !inCode {
				written = util.UnescapePunctuations(written)
			}
			words.Write(written)
			if node.SoftLineBreak() || node.HardLineBreak() {
				words.WriteByte(' ')
			}
		case *ast.String:
			words.Write(node.Value)
		case *ast.AutoLink:
			words.Write(node.Label(source))
			return ast.WalkSkipChildren, nil
		case *ast.RawHTML:
			for i := 0; i < node.Segments.Len(); i++ {
				segment := node.Segments.At(i)
				words.Write(segment.Value(source))
			}
		}
		return ast.WalkContinue, nil
	})
	return words.String()
}
