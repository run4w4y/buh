### `dst-port` — Destination port

Matches a single destination port (`1`–`65535`) or an inclusive port range (`start-end`).

```buh
dst-port:443 => proxy
dst-port:8000-8080 => direct
```
