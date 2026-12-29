`attn module show <module>` now reads like a data sheet. You can tell what a module does without knowing `module.toml`, the file that declares it.

Before, the answer mixed facts with explaining sentences and printed keys and types in the form the file has them, such as `args: {"first":"integer","left?":"integer"}`. Now labelled fields at the top say what runs, where its folder is and how many versions are kept. A table each follows for screens, programs, commands, data and versions. This is the example module Table:

```text
$ attn module show table
Module:    Table (table)
Running:   version 1
Folder:    ~/.attn/modules/<profile>/table
Versions:  1
Stored:    12.2 KB

Screens
  SCREEN   WHERE   OPENS        DRAWN BY      STATUS
  viewer   tile    .csv, .tsv   viewer.luau   not shown (errors unknown)

Programs
  PROGRAM   SCHEDULE        RUN
  table     stays running   python3 table.py

Commands
  COMMAND   RUN BY   READ-ONLY
  rows      table    yes
    Args:
      first     integer
      last      integer
      left      integer (optional)
      right     integer (optional)
      version   string (optional)
    Returns:
      version   string
      columns   integer (optional)
      count     integer (optional)
      header    list of string (optional)
      longest   list of integer (optional)
      rows      list of list of string (optional)

Versions
  VERSION   SAVED              BY       STATUS
  1         2026-12-29 22:19   person   running
```

Problems come before the tables, so you see them first. Each line says whether the module's folder or one of its screens has the problem, and where:

```text
Problems
  Folder (inbox.luau:5): Expected identifier when parsing variable name, got 'return'
  Screen unread (warning): unknown prop `gap` (ignored)
```

A section or column with nothing in it is left out. With more than six versions, only the newest five are listed, and the last line counts the older ones and names the one that runs if it is among them. `--json` still gives every version and is unchanged. The explanations that left the output are in `attn module show --help`.

The other module commands, such as `attn module programs` and `attn module ls`, keep their old words for now. A later change brings them in line.
