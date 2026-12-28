# Bots start workers by themselves

Until now a bot followed the rule that every agent has: start another agent only when the user allows it. So it did long work itself, and the user waited. A bot's own chat now reads its own section on workers instead. It answers with one short line, hands longer work to a worker, and writes once when the result is there.

A worker is an agent that a bot started, or that one of its workers started. Its first message now begins with who it works for, so it knows that its questions go to the bot first and where files for the user belong:

```text
You work for Ledger, one of the user's bots.

- An ask of yours goes to Ledger first, who answers it or brings it to the user. ...
- Put files for the user in /home/ana/Notebook/bots/ledger, unless your task names another place.

Your assignment is "Compare the insurance offers" (seed `s-example`). ...
```

Who reads what:

```mermaid
flowchart LR
  bot["Bot's own chat"] --> workers["Section on workers: start one without asking"]
  routine["Routine's chat"] --> rules["General rules: start one when the user allows it"]
  other["Every other agent"] --> rules
  bot -- starts --> worker["Worker"]
  worker -- starts --> below["Worker below it"]
  worker --> who["Opening begins with the bot's name and folder"]
  below --> who
```

A routine runs with nobody there, so it keeps the general rules. The opening of an agent that no bot started is the same as before.

The words were tried with real agents before this landing: 12 of 12 big jobs went to a worker, and the bot's first message came first in 12 of 12.

The landing acknowledges one failure that is not from this change: the test of an automation whose agent stays between runs hung once after that agent closed itself. Seed s-vr0tjs owns it.
