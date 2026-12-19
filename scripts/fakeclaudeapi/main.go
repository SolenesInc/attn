package main

import (
	"flag"
	"fmt"
	"net"
	"net/http"
	"os"

	"github.com/victorarias/attn/internal/fakeclaudeapi"
)

func main() {
	if len(os.Args) < 2 {
		fail("usage: fakeclaudeapi serve [-addr 127.0.0.1:0] [-script rules.json] | check-idle")
	}
	switch os.Args[1] {
	case "serve":
		serve(os.Args[2:])
	case "check-idle":
		checkIdle()
	case hookCommand:
		recordHook(os.Args[2:])
	default:
		fail("unknown command " + os.Args[1])
	}
}

func fail(message string) {
	fmt.Fprintln(os.Stderr, message)
	os.Exit(2)
}

func serve(args []string) {
	flags := flag.NewFlagSet("serve", flag.ExitOnError)
	addr := flags.String("addr", "127.0.0.1:0", "address to listen on")
	scriptPath := flags.String("script", "", "a JSON list of model rules, as a parity scenario's model key holds")
	_ = flags.Parse(args)
	model := fakeclaudeapi.New()
	if *scriptPath != "" {
		data, err := os.ReadFile(*scriptPath)
		if err != nil {
			fail(err.Error())
		}
		rules, err := fakeclaudeapi.ParseScript(data)
		if err != nil {
			fail(*scriptPath + ": " + err.Error())
		}
		model.Script(rules)
	}
	listener, err := net.Listen("tcp", *addr)
	if err != nil {
		fail(err.Error())
	}
	url := "http://" + listener.Addr().String()
	fmt.Printf("ANTHROPIC_BASE_URL=%s\nANTHROPIC_API_KEY=%s\nENABLE_PROMPT_CACHING_1H=1\n", url, fakeclaudeapi.APIKey)
	fmt.Printf("control: curl %s%s -d '{\"context_tokens\":245000,\"compact\":\"ok|hold|fail\",\"release\":\"<hold>\"}'\n", url, fakeclaudeapi.ControlPath)
	fail(http.Serve(listener, model).Error())
}
