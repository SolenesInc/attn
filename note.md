An agent can press keys and points in a module's screen to try it out. Until now attn took that press as yours. When an agent pressed **Approve** on the Pull requests screen, attn approved the pull request on GitHub and asked nobody.

attn now knows who pressed. An agent's press can still open or move things in your window, such as a pull request's page, a menu, or the question that Merge asks you. attn refuses it every command that changes something, and the screen gets the reason. Your own presses work as before.

This is the Pull requests screen after an agent pressed Approve. Nothing reached GitHub:

![The refusal on the Pull requests screen](https://land-feed.caketroll.cloud/m/SolenesInc/attn/10b62c912e65e271aa874fb957fd50ada7a90c2f57a3ca4ca72201d091850476.png)

An agent's press on Merge opens the question, and only you can answer it:

![The merge question](https://land-feed.caketroll.cloud/m/SolenesInc/attn/0f9685cdd54148cd2fd09af05cae0a12c404410f5687684f0f421e0d57a19691.png)

The hard part is that a press and its effect are far apart. A script may wait, start other work, and act seconds later. So the name of whoever pressed travels with the press:

```mermaid
flowchart LR
  P["Your press"] --> S["The screen's script"]
  A["An agent's press<br/>carries the request's id"] --> S
  S -->|"each command says whose it is,<br/>also after a wait"| C{"attn carries it out"}
  C -->|"yours"| Do["Runs, or asks you first"]
  C -->|"an agent's, opens or moves something"| Open["Opens in your window"]
  C -->|"an agent's, changes something"| No["Refused, with the reason"]
```

Rune, the library that draws attn, marks the input an app sends itself. The script engine keeps the mark on every task that the input starts. A command that runs another screen's script, as the sidebar's list of all agents can, passes the mark on.

Every command in attn's list must now say what an agent may run, and leaving it out does not compile. A new command cannot get your authority by accident.

Two things stay as they were. An agent's press still counts as a press for a module's own commands and for data the module keeps at home. And if an agent's press only sets a value that the screen's own timer reads later, what the timer does counts as the screen's.
