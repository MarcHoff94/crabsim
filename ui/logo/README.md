# crabsim's logo in the window

These pictures are rendered from the brand kit's SVGs in `assets/` at the repository's root, and
built into the window by `src/logo.rs`. Render them again after a change to the logo:

```bash
# The window's icon, the mark on its dark rounded square.
rsvg-convert -w 128 -h 128 assets/crabsim-icon.svg -o ui/logo/icon.png
# The wordmark cropped to what it draws (viewBox 20 21 364 78), white "rab" for dark grounds and
# dark "rab" for light ones, at twice the height the window draws it at.
for theme in dark light; do
  sed 's/viewBox="0 0 430 120" width="430" height="120"/viewBox="20 21 364 78" width="364" height="78"/' \
    assets/crabsim-logo-$theme.svg > /tmp/wordmark-$theme.svg
  rsvg-convert -h 44 /tmp/wordmark-$theme.svg -o ui/logo/wordmark-$theme-44.png
done
rsvg-convert -h 144 /tmp/wordmark-dark.svg -o ui/logo/wordmark-dark-144.png
```

`rsvg-convert` is in `librsvg2-bin` on Debian and Ubuntu. `tests/logo.rs` checks the sizes and that
the wordmark is seen on the top bar in both themes and on the canvas.
