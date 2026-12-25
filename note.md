# A test of the Rust daemon no longer runs a Mac out of threads

One test fills all 1,000 threads that the Rust daemon has for slow disks. Its helper also left a sleeping thread behind for each wait, about a thousand more, and a Mac sometimes refused to start them. The helper's thread now ends with its wait. Only a test changed.

| Threads at most | |
|---|---|
| Before | over 2,000 |
| Now | 1,059 |
