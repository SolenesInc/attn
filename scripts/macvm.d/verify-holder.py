#!/usr/bin/env python3
"""A stand-in agent for verify.sh: one long-lived process that runs each shell
command it receives on DIR/NAME.in, so every macvm call has it as the nearest
non-shell ancestor, and writes the output and exit code to DIR/NAME.out."""
import os
import subprocess
import sys

base = os.path.join(sys.argv[1], sys.argv[2])
while True:
    with open(base + ".in") as requests:
        command = requests.read().strip()
    if not command:
        continue
    done = subprocess.run(["/bin/bash", "-c", command], stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
    with open(base + ".out", "w") as reply:
        reply.write(done.stdout + f"[exit {done.returncode}]\n")
