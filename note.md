The landing gate's slowest Go test now runs its 45 recorded phones beside each other instead of one after another. It checks that a phone of every Home Gateway api still works, and every phone and assertion stays.

Alone on one busy Linux desktop, its package time went from a median of 45 s over 5 runs to 13 s over 10 runs, with no failure either way.

A parallel Go test cannot set environment variables in its own process, which the shared test world does. These replays use a world that hands its variables to its daemon only. Every other test keeps the old world.
