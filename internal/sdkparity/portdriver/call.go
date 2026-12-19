package portdriver

import (
	"bytes"
	"encoding/json"
	"errors"
	"fmt"
	"reflect"
	"strings"
	"unicode"

	"github.com/victorarias/attn/internal/claudesdk"
	"github.com/victorarias/attn/internal/claudesdk/query"
	"github.com/victorarias/attn/internal/sdkparity"
)

type callLine struct {
	Call   string          `json:"call"`
	Result json.RawMessage `json:"result,omitempty"`
	Threw  bool            `json:"threw,omitempty"`
}

// call runs a call step: the *query.Query method named as the TypeScript method, with each JSON argument decoded
// into its parameter. A method whose last result is an error threw when that error is not nil.
func (r *run) call(s sdkparity.StepSpec) error {
	if r.q == nil {
		return fmt.Errorf("call %s before the query started", s.Call)
	}
	method := reflect.ValueOf(r.q).MethodByName(goName(s.Call))
	if !method.IsValid() {
		return fmt.Errorf("the port's Query has no method for %s", s.Call)
	}
	t := method.Type()
	args := []reflect.Value{reflect.ValueOf(r.ctx)}
	if t.NumIn() == 0 || t.In(0) != args[0].Type() {
		args = nil
	}
	markers := r.markers()
	for i, raw := range s.Args {
		at := len(args)
		if at >= t.NumIn() {
			return fmt.Errorf("%s takes %d arguments, the step gives %d", s.Call, t.NumIn(), len(s.Args))
		}
		if IsThrows(raw) && t.In(at) == reflect.TypeFor[query.Prompt]() {
			args = append(args, reflect.ValueOf(query.Stream(throwsAtFirstRead)))
			continue
		}
		raw, err := markers.Resolve(raw)
		if err != nil {
			return fmt.Errorf("argument %d of %s: %w", i, s.Call, err)
		}
		v := reflect.New(t.In(at))
		if err := json.Unmarshal(raw, v.Interface()); err != nil {
			return fmt.Errorf("argument %d of %s: %w", i, s.Call, err)
		}
		if servers, ok := v.Interface().(*claudesdk.Record[claudesdk.McpServerConfig]); ok {
			for j, f := range *servers {
				(*servers)[j].Value = r.d.inProcess(f.Key, f.Value)
			}
		}
		args = append(args, v.Elem())
	}
	for len(args) < t.NumIn() {
		args = append(args, reflect.Zero(t.In(len(args))))
	}
	record := func(results []reflect.Value) {
		line := callLine{Call: s.Call}
		if n := len(results); n > 0 && t.Out(n-1) == reflect.TypeFor[error]() {
			if err, _ := results[n-1].Interface().(error); err != nil {
				r.d.record(&r.d.out.Calls, callLine{Call: s.Call, Threw: true})
				r.d.record(&r.d.out.Errors, ErrorLine("call:"+s.Call, err))
				r.event("call:" + s.As)
				return
			}
			results = results[:n-1]
		}
		if len(results) > 0 {
			line.Result, _ = json.Marshal(results[0].Interface())
		} else {
			line.Result = json.RawMessage("null")
		}
		r.d.record(&r.d.out.Calls, line)
		r.event("call:" + s.As)
	}
	if s.As == "" {
		issued, returned := r.q.NextCall(), make(chan struct{})
		var results []reflect.Value
		settled := false
		go func() {
			defer close(returned)
			results = method.Call(args)
			r.mu.Lock()
			settled = true
			r.mu.Unlock()
			r.event("settled")
		}()
		select {
		case <-issued:
		case <-returned:
		}
		r.park(func() bool { return settled })
		<-returned
		r.unpark()
		record(results)
		return nil
	}
	issued, returned := r.q.NextCall(), make(chan struct{})
	before := r.lastAs
	r.lastAs = returned
	go func() {
		defer close(returned)
		results := method.Call(args)
		if before != nil {
			<-before
		}
		record(results)
	}()
	select {
	case <-issued:
	case <-returned:
	}
	return nil
}

// IsThrows says a call argument is the marker `$throws`: an iterable whose first read throws.
func IsThrows(arg json.RawMessage) bool { return string(bytes.TrimSpace(arg)) == `"$throws"` }

func throwsAtFirstRead(yield func(claudesdk.UserMessage, error) bool) {
	yield(claudesdk.UserMessage{}, errors.New("the scenario's iterable threw at its first read"))
}

func goName(method string) string {
	if rest, ok := strings.CutPrefix(method, "usage_EXPERIMENTAL"); ok {
		return "UsageExperimental" + rest
	}
	runes := []rune(method)
	runes[0] = unicode.ToUpper(runes[0])
	return string(runes)
}
