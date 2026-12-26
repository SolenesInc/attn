A slow moment on a busy computer no longer replaces a module's screen with "Stopped drawing", so what you type into its fields stays.

attn limits how much processor time a module's script may use in one go, so that a script with an endless loop cannot freeze the window. The limit was 8 ms. A healthy screen can pass that on a busy computer: the Bots page took 37.5 ms once in 154,560 drawings. attn then threw that drawing away, showed "Stopped drawing", and the field you were typing in lost the keyboard.

There are now two limits:

| One run of the script takes | Before | Now |
|---|---|---|
| over 12 ms | stopped at 8 ms, screen replaced | the result is kept, and it counts as a strike |
| 100 ms | stopped at 8 ms | stopped, and it counts as a strike |

Three strikes in 10 seconds stop the screen, as before. So a screen that is slow once goes on, and one that is slow each time still stops within its first few drawings. Strikes now also count for button presses, timers and the functions that order and draw a list, which had none when they were slow and still finished.

The stopped card says what was slow: "Last: render() took 20 ms (limit 12 ms)".

The trade-off is a script that never ends. It now holds the window for three frames of about a tenth of a second, once, before it is stopped. Those frames were about 10 ms each. A list whose rows never end costs no more than that: after three strikes the rest of its rows stay empty.

On a machine at load 116, a test that types into the Bots page's routine form lost text in 8 of 672 runs on the old code and in none with this change. That run had a limit of 50 ms. This change follows the one that stopped counting time on the clock.
