#!/usr/bin/python3
"""Stands in for the claude CLI. FAKE says how it ends; what it was given goes to $HOME/claude.log."""
import json, os, sys, time

how = os.environ.get("FAKE", "ok")
log = open(os.environ["HOME"] + "/claude.log", "w")
print(json.dumps(sys.argv[1:]), file=log)
for name in sorted(os.environ):
    if name.startswith(("CLAUDE", "ANTHROPIC", "ATTN", "FAKE")):
        print(name + "=" + os.environ[name], file=log)
log.flush()


def say(message):
    print(json.dumps(message), flush=True)


print("claude says hello", file=sys.stderr, flush=True)
if how == "crash":
    sys.exit(3)
for line in sys.stdin:
    message = json.loads(line)
    print(line, end="", file=log, flush=True)
    if message["type"] == "control_request":
        answer = {"subtype": "success", "request_id": message["request_id"], "response": {}}
        say({"type": "control_response", "response": answer})
    if message["type"] != "user":
        continue
    if how == "hang":
        time.sleep(30)
    if how == "none":
        sys.exit(0)
    result = {
        "type": "result", "subtype": "success", "duration_ms": 1, "duration_api_ms": 1, "is_error": False,
        "num_turns": 1, "result": "a <red> square & é", "session_id": "s", "total_cost_usd": 0.012345, "usage": {},
        "modelUsage": {}, "permission_denials": [], "uuid": "u",
    }
    if how == "error":
        result.update(is_error=True, result="no credit")
    if how == "turns":
        result.update(subtype="error_max_turns", errors=["too many"])
        del result["result"]
    if how == "tiny":
        result.update(total_cost_usd=0.0000001, num_turns=3)
    say(result)
print("end of input", file=log)
