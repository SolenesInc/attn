An automation can now run once: `schedule.at` takes a local date and time, and the app's form has **Once** beside Every, On days, Monthly and Cron. The home removes the automation once that time has passed and no run of it is pending.

`attn automation revert <id>` undoes the newest change to an automation, a removal included. attn keeps the newest 10 versions. In exchange, a removed automation no longer stays for good: it goes with its runs and versions after 14 days.

![Making a one-time automation with Once, opening it again, and the panel without it after its time (the wait is cut out)](https://land-feed.caketroll.cloud/m/SolenesInc/attn/5388e10fe3e004ef6f23632d294bfbbfb6aafad461fad1e1b5d2954d63759613.mp4)
