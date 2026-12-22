The home no longer locks up when an app connects just as a module's program starts.

Listing a module's programs and starting one took the same two locks in opposite order. When they met, the app got nothing after that module, every later question about programs waited forever, and only a restart of the home ended it. It needs `modules_enabled` and a started program, such as Glance's.

It has been possible since module programs landed on 19 December. The tests of module folders found it on a Mac, where one of them hung in 1 of 40 runs. A new test holds a program's start while an app connects: it hangs with the old order, and passed 150 times on that Mac with the new one.
