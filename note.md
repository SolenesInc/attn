# The chat plays no longer fail on a slow machine

A chat play runs a scripted conversation against the daemon and compares each step with what the Go daemon did. The play that restarts the daemon after every step of a Claude start could fail when the machine was busy, and it blocked landings that had nothing to do with it.

Claude gets 60 seconds to start, and the daemon stores the moment at which that time is up. The test was meant to control time, but real time still came in at two places:

- each restarted daemon read the machine's clock again
- the process that hosts the agent stamps every line of its journal with the machine's time

So a play that took a minute to run used up Claude's minute, and the daemon ended the agent, as it should.

```mermaid
flowchart LR
  subgraph Before
    M1[machine's clock] --> D1[each new daemon] --> B1[startup time left]
    M1 --> J1[journal stamps] --> B1
  end
  subgraph After
    P[play: 1 ms a step] --> D2[each new daemon] --> B2[startup time left]
    P --> J2[journal stamps] --> B2
  end
```

Now the test clock can stand still between its steps. A daemon told so takes its time only from the play's start and the steps since, and dates a journal line by the steps taken before it. The play moves the clock 1 ms after each step and for each new daemon, however long that takes in reality.

With 2% of one CPU, where the play takes over two minutes, it failed 4 of 4 times before and passes 5 of 5 now. The Go daemon printed 21 of the expected files again, as stamps now move with every step. Only tests use this clock, and tests that do not ask for a standing clock keep the one they had.
