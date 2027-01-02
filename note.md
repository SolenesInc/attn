On the phone, you can now tell from the movement alone whether you are still with the same agent.

Moving between one agent's questions, its terminal and its chat slides the page sideways, in the direction of the stop on its track:

![Two questions of one agent](https://land-feed.caketroll.cloud/m/SolenesInc/attn/c9c94ffd99626c9a616e41decd13782fd54802c8d235a47641b3adfcc3b56ffd.mp4)

Finishing with an agent lifts its page away, and the next agent that waits is already underneath:

![Settling an agent shows the next one](https://land-feed.caketroll.cloud/m/SolenesInc/attn/52f2da8fbeb631629b60b01c49fc93f1b14f28f72f4b26566faf1c9445733520.mp4)

You can also choose where settling leads. Pairings has a new choice, "After you settle an agent". It starts at "Open the next agent", it stays after the app restarts, and it counts for every pairing on that phone:

![The choice in Pairings](https://land-feed.caketroll.cloud/m/SolenesInc/attn/fc0710a00f7e219df0558637e9b7d9f34ae1892d8b232a4cae74ffc07e5749aa.png)

With "Go back to the queue", the page lifts away from the queue instead:

![Settling goes back to the queue](https://land-feed.caketroll.cloud/m/SolenesInc/attn/f67d0fa81d83005a8af841b32db2984ce2338a3aa9c930f6a5de6cbff34388da.mp4)

An agent that still has something for you keeps you with it, whatever you chose:

```mermaid
flowchart TD
    done["You settle an agent, or send an answer"] --> more{"Does this agent have<br/>more for you?"}
    more -- yes --> side["Its next question slides in"]
    more -- no --> choice{"Your choice in Pairings"}
    choice -- "Go back to the queue" --> queue["The page lifts away from the queue"]
    choice -- "Open the next agent" --> waits{"Does another agent wait?"}
    waits -- yes --> next["The page lifts away from the next agent"]
    waits -- no --> queue
```

Before, each of these moves went through the queue: three navigations ran one after the other, so the queue flashed by and the old page always left to the right. Now a move is one step from page to page. The tab bar stays still below the pages. A page that leaves keeps its look until it is gone, so its form no longer collapses, its Settle button no longer vanishes, and a closing keyboard no longer makes it drop. Tapping the track with the keyboard open now works on the first tap.

With Reduce Motion on, both movements are a short fade:

![Settling with Reduce Motion on](https://land-feed.caketroll.cloud/m/SolenesInc/attn/11a22b16508aac317990ea81a467718213f474db9984d2cac33200d383374bd9.mp4)

Back, and opening an agent from the queue, move as before. So do wide windows, where the list stands beside the page. The clips come from an iPhone simulator. The movement has not been tried on a real phone, an iPad or Android.
