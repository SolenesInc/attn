A build now shows its real cost under the agent that runs it. The process list of a machine (the Machines tile, and `attn machine ps`) counts the CPU of processes that already ended, and gives it to the agent that started them.

**Why it was wrong.** A build is hundreds of compiler runs that live for a second or less. The list compares two readings of the machine's processes, so a run that started and ended between them belonged to nobody. An agent in the middle of a big build could look idle while the machine was full.

**How it works now.** When a program waits for a child to finish, the system adds the child's CPU time to the program's own record. attn now reads that record too. It subtracts what a child had already used by the last reading, so nothing counts twice.

```mermaid
sequenceDiagram
    participant S as Agent's shell
    participant C as Compiler run
    participant A as attn
    A->>S: reading 1
    S->>C: starts
    C->>C: uses 3 s of CPU
    C-->>S: ends, its 3 s move to the shell's record
    A->>S: reading 2 finds the 3 s in the shell's record
```

In the list, the agent's total includes that CPU, and a line under it says how much of the total it is. Look at the third line here:

```
$ attn machine ps ai-sandbox
OWNER                                                    PID      CPU   MEMORY
fix-wire-types                                                    4.2   60 MB
  /usr/libexec/gcc/x86_64-linux-gnu/13/cc1 -quiet …     2371383   1.0   39 MB
  (ended since the last reading)                                  3.2
```

How much of each machine's busy CPU the list can explain, over 10 seconds while agents were building:

| Machine | Busy cores | Explained before | Explained now |
| --- | --- | --- | --- |
| Linux desktop | 18.4 | 15.3 (83%) | 17.3 (94%) |
| Linux VM | 21.0 | 16.2 (77%) | 18.4 (87%) |

**What it still misses.** If a parent ends before its child, the child's CPU goes to whichever process adopts it, so it can show under another owner or not at all. A filter that keeps only some of an agent's processes leaves the ended ones out, because nobody can tell whether they would have matched.

This is the first of three steps towards a new Machines tile that draws each agent's load as a stream over the last hour.
