### `*` — Catch-all rule

Matches all remaining traffic not matched by earlier rules.

Must appear as a standalone rule (`* => proxy | direct | reject`). When omitted, unmatched traffic defaults to `direct`.

```buh
* => direct
```
