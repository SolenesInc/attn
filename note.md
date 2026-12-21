Fix TestBridgeExitsWhenDaemonClosesWhileStdinStaysOpen to send an SSH banner before awaiting SSH-2.0-Go now that serveConn selects transport by first byte (dccf0d90aa).
