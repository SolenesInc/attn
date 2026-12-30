Retrying a chat send from the main window after a pop-out window originally sent it now delivers the daemon's reply back to the main window instead of leaving the message stuck in **Sending**.

When a pop-out window sent a message under a request ID and later handed the composer back to the main window (for example across a profile switch), the shared request-owner map still pointed that request ID at the pop-out window. When the main window resent the message under the same request ID, `claim_request` did nothing in the main window, so the reply still routed to the pop-out and was dropped.

`State::claim_request` now clears any earlier owner whenever the main window sends a request, so whichever window sends a request ID owns its reply.
