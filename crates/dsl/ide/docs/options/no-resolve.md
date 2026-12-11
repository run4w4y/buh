### `no-resolve` — Skip DNS resolution

Prevents the client from resolving domain names to IP addresses before evaluating an `ip-cidr` or `@rule-set` matcher.

```buh
ip-cidr:10.0.0.0/8,no-resolve => direct
@ru-ip,no-resolve => direct
```
