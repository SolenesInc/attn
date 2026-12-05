package daemon_test

import (
	"bytes"
	"encoding/base64"
	"fmt"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/modelcontextprotocol/go-sdk/mcp"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

// shotsAnswered runs script through attn_do while the app at shower answers each view shot, in order, with pictures.
func shotsAnswered(t *testing.T, caller agentToolsCaller, shower *testworld.Peer, script string, pictures ...string) *mcp.CallToolResult {
	t.Helper()
	mark := len(shower.Log())
	done := make(chan *mcp.CallToolResult, 1)
	go func() {
		result, err := caller.tool(t, "attn_do", map[string]any{"script": script}, nil)
		if err != nil {
			t.Errorf("attn_do: %v", err)
		}
		done <- result
	}()
	for _, picture := range pictures {
		request := testworld.AwaitSince[protocol.ViewTileRequestMessage](shower, mark, protocol.EventViewTileRequest, nil)
		mark = len(shower.Log())
		shower.Send(protocol.ViewTileResultMessage{Cmd: protocol.CmdViewTileResult, RequestID: request.RequestID, Success: true, Png: protocol.Ptr(picture)})
	}
	result := <-done
	if result == nil || result.IsError {
		t.Fatalf("attn_do running %s answered %+v", script, result)
	}
	return result
}

func answeredPictures(t *testing.T, result *mcp.CallToolResult) []string {
	t.Helper()
	var pictures []string
	for i, content := range result.Content {
		switch content := content.(type) {
		case *mcp.TextContent:
			if i != 0 {
				t.Errorf("the answer's text is content %d, want it first", i)
			}
		case *mcp.ImageContent:
			if content.MIMEType != "image/png" {
				t.Errorf("a picture is %s, want image/png", content.MIMEType)
			}
			pictures = append(pictures, base64.StdEncoding.EncodeToString(content.Data))
		default:
			t.Errorf("the answer holds %T", content)
		}
	}
	return pictures
}

func TestAViewShotThroughTheToolsAnswersWithThePictureWhenTheHarnessShowsPictures(t *testing.T) {
	t.Setenv("ATTN_BROWSER_HOST_TOKEN", browserHostToken)
	w := newWorld(t, fakeagent.Claude)
	app, cli := w.App(), w.Client()
	for _, name := range []string{"agent_tools_enabled", "views_enabled", "scripted_tiles_enabled"} {
		setSetting(t, app, name, "true")
	}
	claudeSession := w.Spawn(app, fakeagent.Claude, w.Path("shop"))
	claude := agentToolsCaller{w: w, bearer: terminalCredential(t, w, app.Terminal(claudeSession))}
	driver := connectDriver(t, w, "snipe-plugin", "snipe", map[string]bool{"agent_tools": true, "resume": true})
	awaitDriverAvailable(app, "snipe")
	_, launch := spawnDriven(w, app, driver, w.Path("shop"))
	plugin := agentToolsCaller{w: w, bearer: launchAgentTools(t, launch).Credential}

	shower := calloutAppPeer(w.World, "", browserHostToken)
	selectProfile(shower, app.SelectedProfile())
	folder := w.Path("board")
	view := filepath.Join(folder, "view.md")
	writeViewFolder(t, folder, map[string]string{"view.md": boardView, "board.luau": boardScript, "cards.json": `[]`})
	if _, err := cli.OpenMarkdown(view, protocol.SessionID(claudeSession)); err != nil {
		t.Fatalf("open: %v", err)
	}
	awaitRunTile(shower, view, 0, func(v *protocol.ViewDocument) bool { return scriptOf(v) != nil })
	second := filepath.Join(w.Path("pictures"), "second.png")
	if err := os.MkdirAll(filepath.Dir(second), 0o755); err != nil {
		t.Fatal(err)
	}
	beside := filepath.Join(folder, "view.shot.png")
	one, other := encodedPicture(t, 3, 2), encodedPicture(t, 5, 4)

	oneShot := fmt.Sprintf(`return view_shot({path: %q})`, view)
	answer := shotsAnswered(t, claude, shower, oneShot, one)
	if got := answeredPictures(t, answer); len(got) != 1 || got[0] != one || !strings.Contains(resultText(answer), beside) {
		t.Errorf("one shot answered %q with %d pictures, want its file %s and the app's picture", resultText(answer), len(got), beside)
	}

	twoShots := fmt.Sprintf(`view_shot({path: %[1]q}); view_shot({path: %[1]q, to: %[2]q})`, view, second)
	answer = shotsAnswered(t, claude, shower, twoShots, one, other)
	if got := answeredPictures(t, answer); len(got) != 2 || got[0] != one || got[1] != other {
		t.Errorf("two shots in one script answered %d pictures, want the app's two in the order taken", len(got))
	}
	for _, file := range []string{beside, second} {
		if !strings.Contains(resultText(answer), file) {
			t.Errorf("two shots answered %q, want it to name %s", resultText(answer), file)
		}
	}

	withoutPictures := shotsAnswered(t, plugin, shower, twoShots, one, other)
	if got := answeredPictures(t, withoutPictures); len(got) != 0 || resultText(withoutPictures) != resultText(answer) {
		t.Errorf("a harness that shows no pictures was answered %q with %d pictures, want the same text as Claude Code's and none", resultText(withoutPictures), len(got))
	}
	saved, _ := os.ReadFile(second)
	if !bytes.Equal(saved, mustDecode(t, other)) {
		t.Errorf("%s holds %d bytes, want the app's second picture", second, len(saved))
	}
}

func mustDecode(t *testing.T, encoded string) []byte {
	t.Helper()
	data, err := base64.StdEncoding.DecodeString(encoded)
	if err != nil {
		t.Fatal(err)
	}
	return data
}
