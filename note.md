A delegate whose dispatcher closed before the delegate's spawn no longer fails its launch with `anchor leaf … does not belong to desktop …`. A missing anchor pane now places the session on its desktop with no anchor, as a missing desktop already places it on the launch desktop. The store drops the anchor in the transaction that places the session, so there is no check-then-place window.

The new `delegation-spawning` pause point lets a wire test close the dispatcher between the delegation and its spawn.
