# An answer tells the agent which artifact version the user saw

Behind `artifacts_enabled`. When the user answers an ask, the agent now also reads each artifact of that ask the user opened in the app they answered from, by name, at the version it showed when they sent:

```
The user opened these artifacts of this ask in the app they answered from, each at the version it showed when they sent:

- stores: version 2
```

So an agent that published version 3 knows the answer was given on version 2. The Mac app and the phone send it (`artifacts_seen` on `ask_answer`, Home Gateway api 21, additive); the version is kept after the tab or the phone's artifact screen closes. An artifact never opened is not listed, and the Linux app, which opens artifacts in the browser, lists none.

Two fixes ride along: the Mac app's artifact tab reads the artifact's name instead of its id, and on the phone the keyboard goes down when the comment box closes (Effect UI's native host never blurred a focused input that left the tree; fixed in the kit patch).

Mac app, in a headless VM: the tab reads `stores`; answered on version 2 while version 3 is offered.

![Mac app take, key frames](https://land-feed.caketroll.cloud/m/SolenesInc/attn/d7a0941e2cdfb0ec6f0b0e1440221fd02a30f366bf3199302f29d35499931d7f.png)

![Mac app take](https://land-feed.caketroll.cloud/m/SolenesInc/attn/51546809bb5e1ee500c02f8d0a5308a9e0fd76248ce4a479e56e1ef61a0db8c7.mp4)

Phone, Android emulator: the keyboard is down 0.3 s after Add, Send and Hide.

![Phone: frames around each input that closes the comment box](https://land-feed.caketroll.cloud/m/SolenesInc/attn/cb5414d9cc7d6417f4cbfd2a9ab3d7f8ab0ef6c7481dbddc8452acf1fa2c8ec2.png)

![Phone take, key frames](https://land-feed.caketroll.cloud/m/SolenesInc/attn/62da9386dba5ee9600ba8da19deff3a322f27105458b2d83d7c6991cb7c8afe9.png)

![Phone take](https://land-feed.caketroll.cloud/m/SolenesInc/attn/f2171fd27c788e284dba03b2a3a5fde1af2419f3e6cdd47587f5b8bfef1b0165.mp4)
