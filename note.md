When an agent outside attn answers an ask, everyone who reads that answer later now sees who gave it.

Programs outside attn can pair with a profile and answer the asks waiting there. The agent that asked was already told which program answered. But anyone who looked the ask up afterwards saw only the answer, and could take it for the user's own word.

`attn ask show` now starts such an answer with one line:

```diff
+Answered by Scout, the user's agent outside attn.
+
 **1. Which store should keep the cache?**

 Answer: Redis
```

When an agent asks a follow-up, the app and the phone show which earlier ask it follows. That line said "you answered" whoever did. It now names the program:

```diff
-Follows Cache store · you answered 10m ago
+Follows Cache store · Scout answered 10m ago
```

The name is the one the program was paired under, so this works for any number of paired programs. An answer from the user, or one that a program passes on as the user's own words, reads as before. attn did not store who answered until now, so asks answered earlier through a paired program keep reading as they did.
