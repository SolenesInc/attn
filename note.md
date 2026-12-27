# Letters such as å show right on a Mac with fish or bash

On a Mac, attn's terminals and agents had no `LANG` when the user's shell was fish or bash. `LANG` tells programs which language and which letters to expect. Without it, `ls` and `less` broke every letter outside English. Now attn gives those sessions `C.UTF-8`.

The same folder in the same terminal, before and after:

```text
before                      after
LANG=[]                     LANG=[C.UTF-8]
text    ??                  text    å
sm<C3><B6>rg<C3><A5>s       smörgås
```

Agents get it too, in a terminal and in a chat. It also stops a crash in Homebrew's bash. Without `LANG`, a script line such as `x=$(LC_ALL=C grep a <<<a)` crashed bash in 33 of 500 runs. With it, 0 of 400 crashed.

zsh users see no change on macOS 26, because Apple's own startup file already sets the same value for zsh.

## Who decides

The first one that has a `LANG` wins:

```mermaid
flowchart LR
  shell["The user's login shell"] -->|sets none| daemon["The environment that attn's daemon started with"]
  daemon -->|has none| mac["C.UTF-8, on a Mac that has it"]
```

So a person who sets `LANG=sv_SE.UTF-8` in their shell's files keeps Swedish dates and messages. `C.UTF-8` changes only which letters programs understand: dates, sorting and messages stay as they were. The Mac's own language and region was the other candidate. It would have changed all three, and some pairs, such as English in Sweden, do not exist on a Mac.

attn reads the login shell once and uses the answer for everything it starts, so the rule sits in that one place. When the shell cannot be read, attn used to go on with an empty answer. Now it goes on with the environment that the shell would have started from, so the same rule holds then.

Linux is unchanged. On macOS before 15.4, which does not have `C.UTF-8`, sessions stay without a `LANG`.

## Checked

- Live on a Mac (macOS 26.5.2, fish, no `LANG`), `main` against this change on two throwaway daemons, without the app: a terminal, an agent in a terminal and a chat. The agents were stand-ins. That was before the daemon's split into crates. Moving the change onto the crates altered only its imports.
- `TestAnAgentGetsTheLanguageOfTheLoginShellThenOfTheDaemonThenOfTheMac`, with `-race`: passes 3 of 3 on the Mac and 3 of 3 on Fedora. It passes on the Mac again on the crates.
- The other login shell tests in `internal/daemon/login_env_wire_test.go` that ran on the Mac pass, except `TestAHarnessOnlyTheLoginPathHasStaysSelectableAfterAFailedCapture`. It fails there 5 of 5 times with this change and 5 of 5 times on `main` without it, and the cause is not known yet.
