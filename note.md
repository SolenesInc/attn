The daemon no longer drops an app that sends commands faster than it answers them. It used to close the connection once 256 commands waited. After the first production home move, the new home was slow to start on a 1.1 GB database and did this four times in 8 s, so the app's connection alert kept flashing until things settled.

- The daemon's reader now waits for a free slot instead of closing. TCP, and the relay's ssh channel for a relayed app, hold the rest.
- The app keeps one seed read on its way per shown seed. It used to read every shown seed again on each garden push, whether or not the last read had answered. It now reads again once the read answers, if the garden changed meanwhile.

Trade-off: pongs now wait behind queued commands, so a daemon that stops answering for more than the 10 s ping timeout still ends the connection.
