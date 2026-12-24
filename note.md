attn's own data folder is now closed on a Mac however its name is typed, and a file search in a folder around it no longer lists what is inside.

The data folder (`~/.attn`) holds items of every profile, so attn refuses to open it by path. Two ways got past that:

- **Another letter case.** attn compared the typed path with the data folder's path as text. A Mac's disk treats `~/.ATTN` and `~/.attn` as one folder, so the second spelling opened, could be saved into, and could be set as a Notebook folder.
- **A search in a folder around it.** The file opener lists every file under the folder you start from. Starting from the home folder, that included the files in `~/.attn`.

attn now asks the disk whether two folders are the same one, walking up from the typed path. It already did this for another profile's Notebook, and both checks share that comparison. The walk also refuses a folder that does not exist yet. The list leaves the data folder out the same way it leaves out another profile's Notebook.

On a Mac, on a throwaway instance named `lettercase`, before and after:

```
$ attn settings set notebook.root ~/.ATTN-LETTERCASE/asks
notebook.root = ~/.ATTN-LETTERCASE/asks

$ attn settings set notebook.root ~/.ATTN-LETTERCASE/asks
settings set: daemon error: notebook.root must be outside the attn data dir (/Users/me/.attn-lettercase)
```

What a profile may open there still opens: files brought from another machine, its modules, its crew members' homes and its automations' checkouts.

Two ways in are not closed by this. A symbolic link that you put in an open folder and that leads into the data folder is still followed, and the path picker still lists the data folder's names.
