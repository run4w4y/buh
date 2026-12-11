### `direct` — Direct

Sends matching traffic directly to its destination, bypassing the proxy.
When no catch-all `* => ...` rule is present, unmatched traffic defaults to `direct`.

- **Mihomo / Clash:** `DIRECT`
- **sing-box:** `direct` outbound
- **Happ:** direct list

```buh
ip-cidr:10.0.0.0/8,no-resolve => direct
```
