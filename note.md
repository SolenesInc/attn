# The prompt editor's partial-save test fails a save again

Nothing changes in the product. The browser test of the prompt editor failed on `main` because a save that it expected to fail succeeded.

The test edits two prompt files, makes one folder read-only and saves. It then checks that the editor reports the failure, keeps the first file as saved and leaves the second unsaved. A recent reorganisation moved the second file out of the read-only folder, so both files were written.

The test now edits a file that is still in that folder. The editor saves files in path order, so the first file is always written before the second is refused, and the test checks each result by name. The page's file watcher is off during this step, because it can also mark the first file as saved and so hide a fault in the save itself.
