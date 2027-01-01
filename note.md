The Quick Capture app test photographed attn's main window instead of the Quick Capture window, because the Mac driver ignored the window title it was asked for. Nobody noticed while the middle of both windows was plain background. Home now shows a list of pull requests, text sits at that spot, and the test fails. That stopped a rehearsed nightly, and would probably have stopped the next real one.

Only the test harness changes. Linux already looked up the window by its title.
