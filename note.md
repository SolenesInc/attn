# A home move shows how far its copy has come

Moving the home used to sit on "Copy to <machine>" with no sign of life for as long as the copy took, which is minutes for a home of a gigabyte or more over ssh. The home now counts the copy's bytes against their total and reports them at most four times a second:

- The band and the machine's row in **Settings → Machines** read "2/6 Copy to studio · 412.0 MB of 1.4 GB".
- `attn home move` prints each step as it begins, and the copy's bytes, which update in place on a terminal:

```
Stop changes
Copy to outpost
  1.1 GB of 1.1 GB
Build database
Switch roles
```

- The daemon log records each step's duration and the copy's rate, such as `home move m-…: copy took 10.374s for 1105764352 bytes (106.6 MB/s)`.

The other steps don't report progress, because they're short. Measured on a copy of a real 1.4 GB home, fence (snapshot plus hashing) takes about 3 s and build under 1 s.

![The Machines row during the copy](https://land-feed.caketroll.cloud/m/SolenesInc/attn/1b7178355389cd2d44cf97f88296e7874e096e103285d957ae087bdcfe5c8350.png)
![The band during the copy](https://land-feed.caketroll.cloud/m/SolenesInc/attn/2bce03d7e3546419032439670cf0b23727b5edc311faa89f42175d8cb9f32af5.png)
