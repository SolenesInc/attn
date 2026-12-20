package portdriver

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"net/http"
	"net/http/httptest"
	"sync"

	"github.com/victorarias/attn/internal/claudesdk"
	"github.com/victorarias/attn/internal/claudesdk/query"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/sdkparity"
)

func mcpCallbacks(o *claudesdk.Options, cb sdkparity.Callbacks, d *driver) {
	if len(cb.OnElicitation) > 0 {
		o.OnElicitation = claudesdk.OnElicitation(d.inOrder("onElicitation", cb.OnElicitation))
	}
	if len(cb.OnUserDialog) > 0 {
		o.OnUserDialog = claudesdk.OnUserDialog(d.inOrder("onUserDialog", cb.OnUserDialog))
	}
	servers, ok := o.McpServers.Get()
	if !ok {
		return
	}
	for i, f := range servers {
		servers[i].Value = d.inProcess(f.Key, f.Value)
	}
}

func (d *driver) inProcess(name string, c claudesdk.McpServerConfig) claudesdk.McpServerConfig {
	spec, declared := d.sc.MCP[name]
	if !declared || spec.Transport != sdkparity.MCPSDK || !c.InProcess() {
		return c
	}
	if !spec.CreateSdkMcpServer {
		c.Instance = fakeMCPServer{d: d, name: name, wait: spec.Wait, h: fakeagent.MCPHandler(name, spec)}
		return c
	}
	tools := make([]query.SdkMcpToolDefinition, len(spec.Tools))
	for i, t := range spec.Tools {
		tools[i] = query.Tool(t.Name, t.Description, t.InputSchema, func(context.Context, json.RawMessage) (json.RawMessage, error) {
			if t.Throw != "" {
				return nil, errors.New(t.Throw)
			}
			return t.Result, nil
		})
	}
	return query.CreateSdkMcpServer(query.CreateSdkMcpServerOptions{Name: name, Tools: tools})
}

func (d *driver) inOrder(name string, answers []sdkparity.CallAnswer) func(context.Context, json.RawMessage) (json.RawMessage, error) {
	var mu sync.Mutex
	next := 0
	return func(ctx context.Context, input json.RawMessage) (json.RawMessage, error) {
		release := d.enter(ctx)
		mu.Lock()
		n := next
		next++
		mu.Unlock()
		if n >= len(answers) {
			return nil, fmt.Errorf("the scenario answers %s %d times, not %d", name, len(answers), n+1)
		}
		aborted := d.watchAbort(ctx, name, answers[n].Wait, input)
		defer aborted.stop()
		if err := d.Callback(ctx, name, answers[n].Wait, release); err != nil {
			return nil, err
		}
		aborted.settle(ctx)
		answer := answers[n].Answer
		d.record(&d.out.Callbacks, struct {
			Callback string          `json:"callback"`
			Input    json.RawMessage `json:"input"`
			Answer   json.RawMessage `json:"answer"`
		}{name, input, answer})
		var thrown struct {
			Throw *string `json:"throw"`
		}
		if json.Unmarshal(answer, &thrown) == nil && thrown.Throw != nil {
			return nil, fmt.Errorf("%s", *thrown.Throw)
		}
		return answer, nil
	}
}

type fakeMCPServer struct {
	d    *driver
	name string
	wait map[string]string
	h    http.Handler
}

func (s fakeMCPServer) Answer(_ context.Context, message json.RawMessage) (json.RawMessage, error) {
	var head struct {
		Method *string `json:"method"`
	}
	_ = json.Unmarshal(message, &head)
	r := s.d.current()
	if head.Method == nil || r == nil {
		return s.answer(message)
	}
	var taken chan struct{}
	if label := s.wait[*head.Method]; label != "" {
		w := r.waiter(label)
		if err := r.waitFor(label, w); err != nil {
			close(w.taken)
			return nil, err
		}
		taken = w.taken
	}
	reply, err := s.answer(message)
	r.event("mcp:" + s.name + "/" + *head.Method)
	if taken != nil {
		close(taken)
	}
	return reply, err
}

func (s fakeMCPServer) answer(message json.RawMessage) (json.RawMessage, error) {
	reply := httptest.NewRecorder()
	s.h.ServeHTTP(reply, httptest.NewRequest(http.MethodPost, "/mcp", bytes.NewReader(message)))
	switch reply.Code {
	case http.StatusAccepted:
		return nil, nil
	case http.StatusOK:
		return bytes.TrimSpace(reply.Body.Bytes()), nil
	}
	return nil, fmt.Errorf("the fake MCP server answered %d: %s", reply.Code, bytes.TrimSpace(reply.Body.Bytes()))
}
