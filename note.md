The home-move stack test now stops both daemons before walking their data folders to check where Brout secrets live on disk.

Previously, `TestHomeMoveTakesTheWholeHomeAlong` ran the disk-scan helper (`filesHolding`) while the new home and old home were still running. Right after restart, the new home's startup backup copies chat sessions into a temporary folder (`backups/unfinished-chat-sessions-backup`) and renames it once finished. Under load, the directory walk could list that temporary folder and then fail to open it after the rename.

Moving the Brout secrets subtest to the end of the test and stopping both daemons before the scan removes the race at its source, matching every other caller of `filesHolding`. The scan helper itself stays strict and swallows no missing-file errors, so a secret written to any lasting file still fails the test.
