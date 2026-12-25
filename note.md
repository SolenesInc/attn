# Rows that a press moves always slide

When a press on a module's screen puts its rows in another order, attn slides them to their places. On a busy machine they could jump instead.

attn marked only the update that carried out the press as animated. But a screen places its rows for at most 4 ms in one update, and a screen that owes drawing time waits for its turn, so some rows could move an update later.

Now a screen that a press changed keeps that until it has drawn every row the press moved, and each of those draws slides. A change that no press made still moves the rows at once.

This was also the cause of a flaky test, `the_rows_that_a_press_puts_in_another_order_slide_there`: it failed 6 of 200 runs under load, and now 0 of 400. Two new tests make each cause happen every time.
