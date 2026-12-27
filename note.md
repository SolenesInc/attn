# Agents now give what the compiler can prove a type, not a test

Since the daemon is Rust, the compiler checks all of its code before every landing that changes it. Tests are slower, and somebody has to choose which ones run. So a promise that a type can carry should not cost a test.

The guide that agents read before they write a test now says so, with the three forms that fit attn:

| The promise | What proves it |
| --- | --- |
| Every variant is handled | a `match` that names each one |
| A fixed table is in order or complete | a `const` assertion, which runs while the code compiles |
| A wrong id, state or value cannot occur inside the daemon | a type that cannot hold it |

A type proves nothing about what arrives over the protocol or the command line, what is already stored, or what a crash leaves behind. Those keep their tests.

This landing deletes no test. An agent that changes code whose test the compiler can replace now replaces that test and says in its commit what proves the promise instead.
