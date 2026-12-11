# `buh` Icon Specification

All custom icons for the `buh` edge console live as standalone `.svg` source files under `crates/ui-kit/icons/`, organized by native optical canvas size. `crates/ui-kit/build.rs` validates every SVG at compile time and compiles them into native Dioxus `rsx!` behind `ui_kit::{Icon, IconName, IconSize}`.

## 1. Visual Style — Classic Duotone

- **Stroke**: Uniform `stroke="currentColor"`, `stroke-linecap="round"`, `stroke-linejoin="round"`.
- **Duotone fill wash**: Enclosed primary surfaces (device screens, shield bodies, badge circles, top rule planes, document sheets, server units) use `fill="currentColor"` with `fill-opacity` tuned per optical tier (`0.16`–`0.22` on `16×16`, `0.16` on `28×28`, `0.14`–`0.18` on `32×32`).
- **Color invariance**: Never hardcode hex, `rgb()`, `hsl()`, `<style>`, or inline `style=` attributes. Every icon inherits text color via `currentColor` so Light/Dark themes and semantic variants (`text-primary`, `text-success`, `text-warning`, `text-destructive`, `text-muted-foreground`) work automatically.
- **No stroke-width overrides**: Never override `stroke-width` via CSS or component props. Calibrated stroke weight is baked into each optical tier's `.svg` source.

## 2. Optical Size Tiers (1.5× Rule)

Icons whose display sizes differ by `1.5×` or more require separate optical drawings rather than scaling a single master.

| Directory | `viewBox` | Live Area | Stroke Width | Duotone Opacity | Display Sizes (`IconSize`) | Purpose |
|---|---|---|---|---|---|---|
| `icons/12/` | `0 0 12 12` | `1.5..10.5` | `1.8` | none | `Xs` (`12px`) | Micro checkbox / select / stepper tick (`check`) |
| `icons/16/` | `0 0 16 16` | `1.5..14.5` | `1.5` | `0.16`–`0.22` | `Xs` (`12px`), `Sm` (`14px`), `Md` (`16px`) | All navigation, controls, actions, feedback, badges, tabs, compact brand (`brand-sm`), and 16px checkmark (`check-md`) |
| `icons/28/` | `0 0 28 28` | `2.5..25.5` | `2.0`–`2.1` | `0.16` | `Brand` (`28px`), `Hero` (`40px`) | `buh` Edge Route Shield brand mark (`brand`) |
| `icons/32/` | `0 0 32 32` | `3.5..28.5` | `1.75` | `0.14`–`0.18` | `Xl` (`32px`) | Empty-state and 404 illustrations (`empty-*`) |

## 3. Geometry & Spacing Rules

- **Minimum gap**: Every cut-out and parallel-line separation must be at least **1 display pixel** wide at the smallest rendered size (prefer `1.5px+` where space permits) so shapes never clog at `14px`.
- **Corner radii**: Match `buh`'s `rounded-md` / `rounded-lg` UI geometry — `rx="1.25"`–`2` on outer frames (`16×16`), `rx="0.9"`–`1` on small inner modules, `rx="2.25"`–`2.5` on `32×32` illustrations.
- **Allowed primitives**: `<path>`, `<rect>`, and `<circle>` only. Avoid `<defs>`, `<clipPath>`, `<mask>`, or transforms so `crates/ui-kit/build.rs` emits minimal, hydration-safe Dioxus `rsx!`.

## 4. Shared Sub-Geometry

Reuse these recurring silhouettes for family cohesion:

- **Edge Route Shield**: Faceted 5-point shield centered at `x = 8` (`16×16`: `M8 1.75L13.25 4V8.1C13.25 11.15 10.95 13.35 8 14.25C5.05 13.35 2.75 11.15 2.75 8.1V4L8 1.75Z`). Shared by `28/brand`, `16/brand-sm`, `16/action-proxy`, and `32/empty-not-found`.
- **Status Circles**: `cx="8" cy="8" r="6.25"` (`16×16`). Shared by `16/check-circle`, `16/alert-circle`, `16/info`, `16/sources`, `16/action-direct`, and `16/action-reject`.
- **Stacked Server Blades**: Two rounded horizontal node blades with status dot and horizontal bar. Shared by `16/nodes` and `32/empty-nodes`.
- **Stacked Rule Planes**: Isometric top diamond + stacked lower chevrons. Shared by `16/bundles` and `32/empty-bundles`.
- **Device Pair**: Left laptop frame paired with foreground smartphone on the right. Shared by `16/devices` and `32/empty-devices` (kept distinct from the single desktop `16/monitor` used by the System theme toggle).

## 5. Accessibility & Usage

- Decorative icons inside labeled buttons, links, badges, or tabs omit `label`, rendering `aria-hidden="true"` and `focusable="false"` so they never alter accessible names.
- Icon-only buttons (`DialogHeader` close, mobile drawer controls, `RuleEditor` move/remove controls) must set an explicit `aria_label` on the enclosing `<button>`.
- Standalone meaningful icons pass `label: Some("...")` to `Icon`, which switches to `role="img"` + `aria-label`.

## 6. Adding New Icons

1. Drop a clean kebab-case `.svg` file into the matching tier folder under `crates/ui-kit/icons/{12,16,28,32}/`.
2. Ensure `viewBox="0 0 N N"` matches the directory, use `currentColor` only, and follow the stroke/opacity/gap rules above.
3. Build `ui-kit` (`cargo test -p ui-kit`) — `build.rs` validates the SVG invariants and automatically exposes the PascalCase variant on `ui_kit::IconName`.
4. Visually audit the new icon at actual display sizes (`14px`/`16px`/`32px`) in both Light and Dark themes before committing.
