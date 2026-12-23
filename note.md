Fixes main's Linux Native job, which rejected a crash log function that only macOS code called. The macOS Chromium code now sets the crash log's flag itself. Crash files say the same as before.
