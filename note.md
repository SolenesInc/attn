# A cut render costs a module screen one strike, and its test counts time

attn stops a module's screen after three strikes: one each time it goes past a limit of time, elements, drawing or memory.

A render that built too many elements and also took more than 12 ms got two strikes, and the second one said it spent the time in one built-in call. The screen stopped early and could name the wrong reason. It now gets one strike, with the true reason.

This came from a flaky test, `every_hostile_tile_ends_stopped_with_its_reason_and_its_neighbor_runs_on`. On a virtual machine under load, the CPU time of a thread also counts time that the host took away: a loop of 0.5 ms was charged up to 28.8 ms. The test now counts time on a clock of its own, so its limits fall in the same place on every machine. It failed 5 of 1,500 runs before and 0 of 1,500 now. The app's clock and its limits do not change.
