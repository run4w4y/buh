### `use` — Module import

Imports a saved rule-set/bundle slug or local `.buh` file path into the current document's lexical scope, optionally bound to a local alias with `as`.

Every `@name` reference in a document must be brought into scope by a `use` declaration.

```buh
use ai-dev
use metacubex-ads as ads
use "./sets/ru-ip.buh" as ru

@ai-dev
@ads => reject
@ru,no-resolve => direct
```
