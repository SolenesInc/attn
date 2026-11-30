The app now notices a dead daemon link in about five seconds, where it used to wait for the OS or, through a relaying daemon, for the bridge to be lost after 60 s.

After 5 s with no byte from the daemon, the link sends a WebSocket ping. If no byte at all arrives within 5 s more, the link reconnects. Any byte counts as an answer, so a large message arriving slowly keeps its connection, and a busy link sends no pings. On macOS a network path change (Network.framework) pings at once under the same deadline instead of dropping a link that may still work.

Measured on a real link frozen without closing: cuts are noticed in 5.1 to 9.4 s, where the base build had not noticed after 120 s. Healthy round trips peak at 4 ms locally and 503 ms through a relaying daemon, so the 5 s deadline is ten times the slowest. Idle cost is one 2-byte ping and pong every 5 s. Recovery after a heal is still set by the ssh bridge: 0.1 s when the ssh survived, 2.5 s when it had to redial.

Trade-off: the handshake still has no deadline, so a redial onto a frozen bridge waits until the bridge is declared lost or the path heals.
