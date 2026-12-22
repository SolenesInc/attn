Test helper only: on Linux 6.8, opening a handle to a process that the kernel is just removing answers EINVAL. The helper now takes that as exited. It failed one test in one of the timing runs.
