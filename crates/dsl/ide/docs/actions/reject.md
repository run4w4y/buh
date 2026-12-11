### `reject` — Reject

Blocks matching connections immediately instead of forwarding them.

- **Mihomo / Clash:** `REJECT`
- **sing-box:** `action: reject`
- **Happ:** block list (not supported on catch-all `* => reject`)

```buh
network:udp && dst-port:443 => reject
@geosite-ads => reject
```
