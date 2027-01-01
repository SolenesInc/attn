package daemon_test

import (
	"cmp"

	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func appShowingTile(app *testworld.Peer, picture string, refusals map[string]protocol.TileRefusal) func(shown string, tiles int) []string {
	answered := map[string]bool{}
	return func(shown string, tiles int) []string {
		var asked []string
		for len(asked) < tiles {
			request := testworld.AwaitSince(app, 0, protocol.EventTileRequest, func(m protocol.TileRequestMessage) bool {
				return !answered[m.RequestID]
			})
			answered[request.RequestID] = true
			asked = append(asked, request.TileID)
			reply := protocol.TileResultMessage{Cmd: protocol.CmdTileResult, RequestID: request.RequestID}
			if request.TileID != shown {
				reply.Refused = protocol.Ptr(cmp.Or(refusals[request.TileID], protocol.TileRefusalNotShown))
				app.Send(reply)
				continue
			}
			reply.Success = true
			if request.Action == protocol.TileActionShot {
				reply.Png = protocol.Ptr(picture)
			}
			app.Send(reply)
			break
		}
		return asked
	}
}
