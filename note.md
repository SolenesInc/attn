Phone Wire tests now pair the way the phone app does: the desktop shows a QR code, and the test phone pairs and talks through the Cloud Relay stand-in. All 43 of them run with the daemon started as a program, and tests can no longer reach `ServeHomeGateway`.

Two hello-time refusals in the home gateway (phone access off, profile gone) are race guards that no phone can reach through a relay, so no Wire test covers them any more. The refusal test now checks what the home does: it drops its relay link when phone access goes off, and it closes a deleted profile's phones itself.
