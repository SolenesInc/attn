#!/usr/bin/env python3
"""Stands in for the daemon's socket for the update commands.

    update-daemon.py '{"<cmd>": [REPLY, ...], ...}'

Each request of a cmd takes that cmd's next reply; the last one repeats. A reply that is a text is sent as it is, null
closes the connection. The requests go to $HOME/requests, but not those of analytics.
"""
import json, os, socket, sys

replies = json.loads(sys.argv[1])
path = os.environ["DATA"] + "/attn.sock"
os.makedirs(os.environ["DATA"], exist_ok=True)
listener = socket.socket(socket.AF_UNIX)
listener.bind(path)
listener.listen(16)
print("listening", flush=True)
seen = set()
while True:
    conn, _ = listener.accept()
    with conn:
        try:
            line = conn.makefile("rb").readline()
            request = json.loads(line)
        except ValueError:
            continue
        cmd = request["cmd"]
        if cmd == "record_analytics":
            continue
        if line not in seen:
            seen.add(line)
            with open(os.environ["HOME"] + "/requests", "ab") as log:
                log.write(line)
        left = replies.get(cmd, [{"ok": False, "error": "unexpected " + cmd}])
        reply = left.pop(0) if len(left) > 1 else left[0]
        if reply is not None:
            conn.sendall((reply if isinstance(reply, str) else json.dumps(reply) + "\n").encode())
