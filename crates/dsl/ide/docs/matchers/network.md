### `network` — Network protocol

Matches the layer-4 transport protocol (`tcp` or `udp`).

```buh
network:udp && dst-port:443 => reject
```
