The check of attn's generated files works again on main. Nothing in the app changes.

That check runs one test about attn's list of commands. The test lived in a package that, since the terminals were converted, also needs the terminal library, and the machine that runs the check does not have it. The test now has a package of its own that needs only the list of commands.
