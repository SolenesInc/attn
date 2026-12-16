package ask

import (
	"fmt"
	"slices"
	"strings"

	"github.com/yuin/goldmark/ast"
	"github.com/yuin/goldmark/text"

	"github.com/victorarias/attn/internal/protocol"
)

// Shells a block may name with shell=.
var Shells = []string{"bash", "zsh", "fish"}

// Command is a shell block of an ask: Index counts them from 1 in reading order across the ask's parts, as every
// client counts them. Host is a machine id, empty for the home's own machine.
type Command struct {
	Index  int
	Text   string
	Host   string
	Folder string
	Shell  string
	Tail   bool
	File   string
}

type blockWords struct {
	shell string
	tail  bool
	file  string
}

func readBlockWords(language string, words []string) (blockWords, error) {
	var read blockWords
	for _, word := range words {
		name, value, _ := strings.Cut(word, "=")
		switch {
		case name == "shell" && slices.Contains(Shells, value):
			read.shell = value
		case name == "shell":
			return blockWords{}, fmt.Errorf("a %s block runs in bash, zsh or fish: write shell=bash, shell=zsh or shell=fish, not %s", language, word)
		case word == "report=tail":
			read.tail = true
		case name == "report":
			return blockWords{}, fmt.Errorf("a %s block reports its exit status and duration; write report=tail to also send its last lines, not %s", language, word)
		case name == "file" && value != "":
			read.file = value
		case name == "file":
			return blockWords{}, fmt.Errorf("a %s block names the file it makes with file=<path>, relative to its folder or from ~/; %s names none", language, word)
		default:
			return blockWords{}, fmt.Errorf("a %s block takes shell=, report=tail and file= after its machine path; attn does not know %s", language, word)
		}
	}
	return read, nil
}

// Commands lists ask's shell blocks in reading order, each with the place the ask's references resolved for its
// address and the words that follow the address.
func Commands(ask protocol.Ask) []Command {
	var found []Command
	for _, part := range ask.Parts {
		if part.Markdown == nil {
			continue
		}
		source := []byte(strings.ReplaceAll(*part.Markdown, "\r\n", "\n"))
		_ = ast.Walk(imageMarkdown.Parse(text.NewReader(source)), func(node ast.Node, entering bool) (ast.WalkStatus, error) {
			block, ok := node.(*ast.FencedCodeBlock)
			if !ok || !entering || block.Info == nil {
				return ast.WalkContinue, nil
			}
			fields := strings.Fields(string(block.Info.Segment.Value(source)))
			if len(fields) == 0 || !slices.Contains(CodeBlockShells, fields[0]) {
				return ast.WalkContinue, nil
			}
			var code strings.Builder
			for i := range block.Lines().Len() {
				line := block.Lines().At(i)
				code.Write(line.Value(source))
			}
			command := Command{Index: len(found) + 1, Text: strings.TrimRight(code.String(), "\n"), Host: protocol.Deref(ask.Host), Folder: protocol.Deref(ask.Cwd)}
			if command.Folder == "" {
				command.Folder = ask.BaseDir
			}
			if len(fields) > 1 {
				for _, reference := range ask.References {
					if reference.Kind == protocol.AskReferenceKindCommand && reference.Text == fields[1] {
						command.Host, command.Folder = protocol.Deref(reference.Host), reference.Path
						break
					}
				}
				words, _ := readBlockWords(fields[0], fields[2:])
				command.Shell, command.Tail, command.File = words.shell, words.tail, words.file
			}
			found = append(found, command)
			return ast.WalkContinue, nil
		})
	}
	return found
}
