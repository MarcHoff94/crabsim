# crabsim's logo

The brand kit's vector assets. The window draws pictures rendered from these (`ui/logo/`, how in
its `README.md`).

| File | What it is |
|---|---|
| `crabsim-icon.svg` | The app icon: the crab-C mark on a dark rounded square, 120 × 120. |
| `crabsim-mark.svg` | The mark alone on a transparent ground, for light or any background. |
| `crabsim-logo-dark.svg` | The wordmark for dark grounds: white "rab", orange mark and "sim". |
| `crabsim-logo-light.svg` | The wordmark for light grounds: dark "rab", orange mark and "sim". |
| `crabsim-banner.svg`, `crabsim-banner.png` | The social preview banner, 1280 × 640, for the repository's settings on GitHub. |

The wordmark is drawn as paths, so it needs no font. The banner's small lines of text use the
viewer's sans-serif font; the PNG was rendered with `rsvg-convert`.

## Colours

| Name | Hex | Use |
|---|---|---|
| Rust orange | `#F05A22` | The primary colour: the mark and "sim". |
| Anthracite | `#16181D` | Dark grounds, and text on light ones. |
| White | `#FFFFFF` | Text on dark grounds, and light grounds. |
| Muted slate | `#9CA3AF` | Subtitles and lines. |

Rust orange on white is 3.4:1, enough for a logo or an icon but not for body text (WCAG AA asks
4.5:1). On dark grounds it is above 5:1.
