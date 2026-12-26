# Sliders on the phone, and pictures of a video that just appeared

Two repairs to what landed today, both found by the review of `main`. Neither changes what you see on the computer.

- **A module's slider works on the phone.** When you dragged a slider in a module's screen, the page around it scrolled and the slider let go without telling the module. The slider now says that it is dragged, as other draggable parts do, so the page stays still.
- **An agent's picture always shows the video.** Just after attn starts, the first video needs a moment before the window can draw it. A picture that an agent took in that moment had an empty room where the video stands. The picture now waits for what it needs, and shows the video.
