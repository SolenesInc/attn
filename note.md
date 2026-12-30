You can now send a page of the Board to an agent from the phone app. Until now the phone showed the Board without its Send bar, so a page you wrote by hand on an iPad had to be sent from the computer.

The bar at the bottom works as on the computer: pick an agent, write a message, and tap **Send**. The agent gets your words, the board and page they are about, and a picture of what is on your screen.

Here you pick the agent on an iPad:

![Picking an agent on the iPad](https://land-feed.caketroll.cloud/m/SolenesInc/attn/169ec0d353e59308fc8f4bf1d80f0335aa33f1ec6385d856860306caa5dfb0e8.png)

And here the message is written, with the keyboard over half of the page:

![Writing the message on the iPad](https://land-feed.caketroll.cloud/m/SolenesInc/attn/f0532048acc02a2405487ac56aba6276a099bc00e71e8cdcdbb46e308d357d23.png)

This is the picture that the agent received. It has the whole page, not only the half above the keyboard:

![The picture the agent received](https://land-feed.caketroll.cloud/m/SolenesInc/attn/9e09234fb0ed98b85b514eb324b59a027b019431564f69fb22241ded7ddae86d.png)

On an iPhone, the agent's name and the hint are shorter, and "Sent to Planner" appears above the bar once the message has arrived:

![Writing the message on the iPhone](https://land-feed.caketroll.cloud/m/SolenesInc/attn/5b8d74807c0650bf6105d71a8888fe3d9d57cc66f14d19cc07b158b4131ffe52.png)
![The message is sent](https://land-feed.caketroll.cloud/m/SolenesInc/attn/3db4e6c3906b4063035acbcbd1b0736983cc4dabcc5e30460482ae188eacdc76.png)

How it goes, step by step:

```mermaid
sequenceDiagram
    participant P as Person
    participant A as Phone app
    participant H as Home (the computer)
    participant G as Agent
    P->>A: taps Send
    Note over A: the app has the message from here on
    A->>A: closes the keyboard, waits until the page stands still, takes the picture
    A->>H: brings the picture, in pieces
    A->>H: sends the message, which names the picture and the module
    H->>G: "Message from the user, sent from the module Board."
    H-->>A: arrived, or why not
```

When the picture does not reach the computer, nothing is sent and the Board says why. Your words stay in the field until the message has arrived. If you leave the Board right after you tap **Send**, before the picture is taken, the message still goes, and it tells the agent that it has no picture.

This is not only for the Board. Any module's screen on a phone can now send such a message, with the same rule as on the computer: only your own tap or key on a screen that you see sends it.

An older phone app sends as before. A computer with an older attn cannot tell the agent which screen a message comes from, so the phone asks you to update attn there instead of sending. The Board stays behind its experimental switch, off by default. This was tried on an iPad and an iPhone simulator, with a stand-in for the agent. It was not tried on Android, which uses the same code.
