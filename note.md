**Fixes the red "Script tests" job on main.**

`scripts/land_test.sh` could fail on a loaded machine with "Linux clippy was still running when every other
check had passed". The gate asked bash whether the clippy process had exited. The test could only signal that
the script was done writing, and the exit can come later. The gate now goes by the verdict the script wrote.

For a landing from a Mac, a verdict that arrives just as the other checks finish now counts.
