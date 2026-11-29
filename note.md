# A home move compresses its copy

The first production move of a home spent about 43 of its 47 seconds copying 1.4 GB, limited by a link of about 32 MB/s. The home now sends the move's database snapshot and data files through zstd at its fastest level, and the target unpacks them. Both machines run the same build, which the move's checks already require, so there's no negotiation.

Measured on a copy of that home's database: 1,105,764,352 bytes went over the wire as 190,243,580 (5.8× fewer), and a local move's copy fell from 10.4 s to 2.9 s. At the production link's speed, that estimates the copy at about 6 s instead of about 35 s. The copy's progress still counts the home's own bytes, and the daemon log now says how many went over the wire:

```
home move m-12ecbcdfeee0: copy took 2.925s for 1105764352 bytes, 190243580 over the wire (378.0 MB/s)
```
