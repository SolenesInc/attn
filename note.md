When attn's Rust code replaces a file and the disk refuses the new content, the old file now stays.

Some disks, such as network folders and folders with a quota, accept a write and say only when the file is closed that they could not keep it. The Go code asks. Seventeen places in the Rust code that is to replace it closed the file without asking. They could then have put an empty or cut file in the place of a good one: a crew letter, a chat picture, the record of a module's programs, the key of attn's cloud link.

```mermaid
flowchart LR
  W[write the new file beside the old one] --> C{close it}
  C -- kept --> R[put it in the old one's place]
  C -- refused --> K[keep the old file, report the error]
```

Most of these writers now share one call that writes, closes and reports which of the two failed. A test runs seven of them against a disk that refuses at the close, and it fails on the code before this change.
