#!/usr/bin/env python3
"""A daemon that answers from a script, for commands that talk to attn's socket.

usage: fake-daemon.py SOCKET SCRIPT

SCRIPT is a JSON list with one entry for each connection, and the last entry answers every connection after it. An entry is
a list of frames: an object is sent as one JSON line, a string is sent as it is, {"_echo": NAME} sends an error reply that
quotes the request it got, and {"_hold": true} keeps the connection open until the client closes it. After its last frame
the connection is closed. {"_away": SECONDS} in place of an entry removes the socket and listens again after that time.

A request that only records analytics is read and not counted. Every other request is appended to SOCKET.requests, one JSON
object a line. The program prints a line once it listens.
"""
import json
import os
import socket
import sys
import time


def read_request(conn):
    text = b""
    while True:
        chunk = conn.recv(65536)
        if not chunk:
            return None
        text += chunk
        try:
            return json.loads(text)
        except ValueError:
            continue


def answer(conn, request, frames):
    for frame in frames:
        if isinstance(frame, str):
            conn.sendall(frame.encode())
            continue
        if frame.get("_hold"):
            while conn.recv(65536):
                pass
            return
        if "_echo" in frame:
            frame = {"ok": False, "error": json.dumps(request.get(frame["_echo"]), sort_keys=True)}
        conn.sendall(json.dumps(frame).encode() + b"\n")


def listen(path):
    listener = socket.socket(socket.AF_UNIX)
    listener.bind(path)
    listener.listen(16)
    return listener


def main():
    path, script = sys.argv[1], json.loads(sys.argv[2])
    os.makedirs(os.path.dirname(path), exist_ok=True)
    listener = listen(path)
    print("ready", flush=True)
    turn = 0
    while True:
        entry = script[min(turn, len(script) - 1)]
        if isinstance(entry, dict):
            listener.close()
            os.unlink(path)
            time.sleep(entry["_away"])
            listener = listen(path)
            turn += 1
            continue
        conn, _ = listener.accept()
        with conn:
            try:
                request = read_request(conn)
                if request is None:
                    continue
                if request.get("cmd") == "record_analytics":
                    conn.sendall(b'{"ok":true}\n')
                    continue
                turn += 1
                with open(path + ".requests", "a") as log:
                    log.write(json.dumps(request, sort_keys=True) + "\n")
                answer(conn, request, entry)
            except (BrokenPipeError, ConnectionResetError):
                pass


main()
