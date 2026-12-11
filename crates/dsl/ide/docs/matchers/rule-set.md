### `rule-set` — Rule set (legacy syntax)

Matches an imported headless rule-set. Prefer the shorthand `@name` syntax with an explicit `use` import instead.
Supports `,no-resolve` for IP-based rule-sets.

```buh
use ru-ip

@ru-ip,no-resolve => direct
```
