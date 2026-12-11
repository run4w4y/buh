### `ip-cidr` — Destination IP CIDR

Matches destination IPv4 or IPv6 addresses within a CIDR prefix.
Supports `,no-resolve` to avoid DNS resolution on domain-based requests.

```buh
ip-cidr:10.0.0.0/8,no-resolve => direct
ip-cidr:fc00::/7,no-resolve => direct
```
