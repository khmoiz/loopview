# loopview brand

![loopview logo](logo.png)

<img src="icon-256.png" width="128" alt="loopview icon"> <img src="icon-64.png" width="64" alt="loopview icon, 64 px"> <img src="icon-32.png" width="32" alt="loopview icon, 32 px"> <img src="favicon-16.png" width="16" alt="loopview favicon, 16 px">

These files are the official loopview brand. Use them as they are. Do not redraw or restyle them.

| File | Use |
|---|---|
| `logo.png` | README header and anywhere the full name shows |
| `social-card.png` | GitHub social preview (1280 x 640) |
| `icon.svg`, `icon-512.png` to `icon-32.png` | Avatar, app and page icon, 32 px and up |
| `favicon.svg`, `favicon-16.png`, `favicon.ico` | 16 px only. Drawn on its own grid. |
| `banner.ansi`, `banner.txt` | Terminal banner for `--help`, `--version` and the splash |

## The parts

- **Loop:** a heavy silver line with round gold corner nodes. In the logo and the social card the lines run into each node. In the terminal banner the node is `●` in its own cell. A terminal cannot draw across cells, so a small gap stays above or below it. In the icon the four stage marks are the corners.
- **Stage marks, in loop order:** plan ▼ `#5B9BFF`, run ▶ `#5FD0D8`, review ◆ `#B487FF`, rework ◀ `#E79AC0`.
- **Word:** box-drawing letters in two-tone silver: mid `#A2AAB5`, bright band `#E3E8EE`, darker foot `#8694A2`.
- **Gold:** `#D9B566`, for nodes and accents only.
- **Background:** `#111315`.

## Rules

- In the app, ▲ means amber (stuck). Plan uses ▼ only.
- Glow stays at the approved level: a faint tint next to each mark, and only in the images. The terminal banner has no glow.
- The terminal banner uses only characters that Menlo has, one cell each.
