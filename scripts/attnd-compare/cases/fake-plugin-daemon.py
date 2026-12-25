#!/usr/bin/env python3
"""Stands in for the daemon's web socket, on 127.0.0.1 only.

    fake-plugin-daemon.py PORT LOG STEP...

It prints a line once it listens, takes one connection and does the steps:
  open              answer the handshake
  answer:TEXT       send TEXT in place of a handshake (\r and \n are escapes)
  read              wait for a message of the client and write it to LOG
  text:JSON         send a message
  big:N             send a message of N bytes
  half              send the start of a frame
  ping              send a ping
  close:CODE:WHY    send a close frame
  drain             read until the client goes, and write its frames to LOG
  hang              keep the connection and say nothing
  hangup            end the connection
"""
import base64, hashlib, socket, struct, sys, time

port, log, steps = int(sys.argv[1]), open(sys.argv[2], "w"), sys.argv[3:]


def exactly(n):
    got = b""
    while len(got) < n:
        more = conn.recv(n - len(got))
        if not more:
            raise EOFError
        got += more
    return got


def frame():
    first, size = exactly(2)
    masked, size = size & 0x80, size & 0x7F
    if size == 126:
        size = struct.unpack(">H", exactly(2))[0]
    elif size == 127:
        size = struct.unpack(">Q", exactly(8))[0]
    mask = exactly(4) if masked else b"\0" * 4
    body = bytes(b ^ mask[i % 4] for i, b in enumerate(exactly(size)))
    opcode = first & 0x0F
    print(opcode, body.hex() if opcode == 8 else body.decode("utf-8", "backslashreplace"), file=log, flush=True)
    return opcode


def send(opcode, body):
    size = len(body)
    if size < 126:
        head = struct.pack(">BB", 0x80 | opcode, size)
    elif size < 1 << 16:
        head = struct.pack(">BBH", 0x80 | opcode, 126, size)
    else:
        head = struct.pack(">BBQ", 0x80 | opcode, 127, size)
    conn.sendall(head + body)


listener = socket.socket()
listener.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
listener.bind(("127.0.0.1", port))
listener.listen()
print("listening", flush=True)
conn, _ = listener.accept()
request = b""
while not request.endswith(b"\r\n\r\n"):
    request += conn.recv(1)
lines = request.decode().split("\r\n")
headers = {name.lower(): value for name, value in (line.split(": ", 1) for line in lines[1:] if line)}
print(lines[0], file=log, flush=True)
try:
    for step in steps:
        what, _, rest = step.partition(":")
        if what == "open":
            key = headers["sec-websocket-key"] + "258EAFA5-E914-47DA-95CA-C5AB0DC85B11"
            accept = base64.b64encode(hashlib.sha1(key.encode()).digest()).decode()
            conn.sendall(
                b"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n"
                b"Sec-WebSocket-Accept: " + accept.encode() + b"\r\n\r\n"
            )
        elif what == "answer":
            conn.sendall(rest.encode().decode("unicode_escape").encode())
        elif what == "read":
            while frame() not in (1, 2):
                pass
        elif what == "text":
            send(1, rest.encode())
        elif what == "big":
            send(1, b" " * int(rest))
        elif what == "half":
            conn.sendall(b"\x81\x05he")
        elif what == "ping":
            send(9, b"are you there")
        elif what == "close":
            code, _, why = rest.partition(":")
            send(8, struct.pack(">H", int(code)) + why.encode())
        elif what == "drain":
            while frame() != 8:
                pass
            send(8, struct.pack(">H", 1000))
        elif what == "hang":
            time.sleep(120)
        elif what == "hangup":
            conn.shutdown(socket.SHUT_RDWR)
            conn.close()
except (EOFError, ConnectionError):
    pass
time.sleep(120)
