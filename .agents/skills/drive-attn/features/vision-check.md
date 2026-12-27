# Vision check

Ask a model one question about an image. An agent that took a screenshot
asks, for example, whether a button is blue. The verb prints one answer on
stdout and the model, cost and turns on stderr. The verb makes one call to
Claude Code, whatever harness the agent runs in, and never touches the daemon.

## Sub-features

- `vision-ask`: one image (`.png`, `.jpg`, `.jpeg`, `.gif` or `.webp`) and one question, one answer.
- `vision-json`: `--json` prints one line with the answer, model, cost, turns and `is_error`.
- `vision-model`: `--model` picks the model (`sonnet` by default) and `--timeout` bounds the call (120 seconds by default).

## How to get to it

### People

- Their own shell: the same verb agents use, below. Nothing in the app calls the verb.

### Agents

- `attn vision-check <image> <question> [--model sonnet] [--timeout 120s] [--json]` (`rust/attnd/commands/src/vision_check.rs`).
- Prompts: none. Agents find the verb in `attn --help`.

## Driving it

Preconditions:

- Use the baseline instance. Vision check needs no daemon and no session, so `./attn` in the instance shell stands in for the agent.
- Make a proof folder holding a stand-in `claude` and an image, so no real model is called:

```bash
P=$(mktemp -d /tmp/drive-attn-vision-check.XXXX) && echo "export P=$P" >> $DRIVE_ENV && mkdir -p $P/bin
cat > $P/bin/claude <<EOF
#!/bin/sh
printf '%s\n' "\$@" > $P/argv
read -r init
id=\$(printf '%s' "\$init" | sed -n 's/.*"request_id":"\([^"]*\)".*/\1/p')
printf '{"type":"control_response","response":{"subtype":"success","request_id":"%s","response":{}}}\n' "\$id"
read -r user
printf '%s\n' "\$user" > $P/stdin
echo '{"type":"result","subtype":"success","is_error":false,"result":"the button is blue","total_cost_usd":0.0234,"num_turns":1}'
cat > /dev/null
EOF
chmod +x $P/bin/claude
printf 'PNG pixels' > $P/shot.png
```

- **Ask.** Run `PATH="$P/bin:$PATH" ./attn vision-check $P/shot.png "What color is the button?"`. The command prints `the button is blue` on stdout and `vision-check: model=sonnet cost_usd=0.0234 turns=1` on stderr, and exits 0. `$P/argv` holds `--input-format`, `stream-json`, `--model=sonnet` and `--max-turns=1`. `$P/stdin` holds one JSON user message with the question and the image as base64 `image/png`.
- **JSON.** Add `--json` to the same command. The command prints `{"answer":"the button is blue","model":"sonnet","cost_usd":0.0234,"num_turns":1,"is_error":false}` on stdout and nothing on stderr.
- **Another model.** Add `--model opus --timeout 30s`. `$P/argv` shows `--model=opus`.
- **Refusals.** `./attn vision-check $P/shot.bmp "x"` exits 1 with `vision-check: unsupported image extension ".bmp" (supported: .png, .jpg, .jpeg, .gif, .webp)`. `./attn vision-check $P/shot.png` exits 2 with `vision-check: usage: attn vision-check <image> <question> [--model sonnet] [--timeout 120s] [--json]`. To see a model error, edit the stand-in to answer `"is_error":true`. The command then prints the `result` text on stderr and exits 1.
- **Proof.** In `$P`, keep each command with its stdout, stderr and exit code, and keep `argv` and `stdin` after the first ask. Name each file for its way in, such as `vision-check-shell-json.txt`.

## Contexts

- **Linux**: works the same where the CLI runs on Linux. The verb finds `claude` on `PATH`, in `~/.npm-global/bin`, or in `~/.local/bin`.
- **Outposts**: the verb runs on the machine where you call it and reads the image from that machine's disk. Neither the home daemon nor the outpost's daemon takes part.
- **Performance and idle cost**: one model call of one turn. The image may be at most 4,500,000 bytes once base64-encoded, about 3.37 million bytes on disk.
- **Harnesses**: the verb always calls Claude Code, whatever harness the agent runs in, so an agent on any other harness needs Claude Code installed and signed in. The call runs one turn through the SDK port with no tools, `--strict-mcp-config` and empty `--setting-sources`.

## Tests

- Stack: `cmd/attnd/vision_check_stack_test.go` plays the reference's `headless/vision-check` recording as `claude`, and `cmd/attnd/vision_check_real_claude_stack_test.go` runs a real Claude Code.

## Gotchas

- The verb runs the `claude` it finds, not the instance's mock agent. Neither `ATTN_CLAUDE_EXECUTABLE` nor the baseline's refusal of headless model tasks affects the verb. Without the stand-in, the verb sends the image to a real model and costs money.
- `./attn vision-check --help` alone prints the usage line and exits 0. With another argument first, such as `./attn vision-check x.png --help`, it parses `--help` as a flag and prints `vision-check: flag: help requested`. Run the verb with no arguments to see the usage line with exit 2.
- The verb reads the image type from the file extension, not the bytes: a JPEG named `.png` goes out as `image/png`.
- Working but wrong: over the size limit, the verb says to "capture with --crop/--max-dim first". Those flags belong to the maintainers' `app/scripts/real-app-harness/capture-app-screenshot.mjs`. The agents that attn runs have no such tool.
