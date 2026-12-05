An outpost's Notebook could flick from in sync back to syncing for about a second with nothing changed, and a home move started in that second was refused ("the Notebook on X is syncing"). Two goroutines each read the sync engine and stored the result whole, so an older read could land last. The engine goroutine now owns the refresh; `configureNotebookSync` asks it to refresh instead of refreshing itself.

Receipt: an injected 60 ms hold of the outpost's startup read failed the home move-back test 4/20 at main and 0/60 with this change.
