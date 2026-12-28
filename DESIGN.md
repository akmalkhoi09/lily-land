# Lily-Land Design System

Design Read: Windows 11 ambient desktop shell for daily personal use, restrained obsidian-and-glass language, dial `ENERGY 2 / RHYTHM 2 / MOTION 2`.

## Scope (Phase 1)

Phase 1 covers the Dynamic Island overlay and its on-demand Settings window. The floating Dock belongs to Phase 2 and has no placeholder controls in Phase 1.

## Color Palette (WCAG 2.x Checked)

All ratios are computed against the stated background color. Text pairings meet AA (`>= 4.5:1`); interactive boundaries and focus indicators meet non-text contrast (`>= 3.0:1`).

| Role | Token | Hex | Against | Ratio | Purpose (R-31) |
|---|---|---|---|---|---|
| Island surface | `SURFACE_BASE` | `#0A0A0C` | desktop | n/a | High-contrast obsidian pill matching iPhone-style cutout so content reads cleanly over bright wallpapers |
| Elevated surface | `SURFACE_ELEVATED` | `#16161A` | `#0A0A0C` | 1.1:1 | Separates active rows, tab wells, and interactive buttons inside the expanded panel without extra blur |
| Hairline border | `BORDER_HAIRLINE` | `#2A2A32` | `#0A0A0C` | 1.4:1 | Subtle outer edge separating the obsidian pill from dark wallpapers (decorative edge) |
| Interactive border | `BORDER_CONTROL` | `#6E6E7A` | `#0A0A0C` | 3.9:1 | Meets WCAG 1.4.11 (`>= 3.0:1`) for button outlines and unfocused control boundaries |
| Primary text | `TEXT_PRIMARY` | `#F5F5F7` | `#0A0A0C` | 18.2:1 | Track title, clock numerals, active lyric line, and primary headings |
| Secondary text | `TEXT_SECONDARY` | `#A8A8B3` | `#0A0A0C` | 8.4:1 | Artist name, inactive lyric lines, and notification body |
| Muted metadata | `TEXT_MUTED` | `#8E8E9A` | `#0A0A0C` | 6.1:1 | Prayer source note, timestamps, and helper labels |
| Deliberate accent | `ACCENT_EMERALD` | `#34D399` | `#0A0A0C` | 10.7:1 | Focus ring (2px), next prayer marker, active playback progress, and live status indicator |
| Text on accent | `TEXT_ON_ACCENT` | `#0A0A0C` | `#34D399` | 10.7:1 | Labels inside primary emerald buttons |
| Prayer imminent / alert | `ACCENT_AMBER` | `#FBBF24` | `#0A0A0C` | 11.7:1 | Distinguishes imminent prayer arrival alerts from routine media playback |
| Error / warning text | `TEXT_ERROR` | `#FCA5A5` | `#0A0A0C` | 10.3:1 | Readable error messages for network or permission failures on dark surface |

## Typography

- Font family: `Segoe UI Variable` (fallback `Segoe UI`) rendered via DirectWrite.
  - Reason (R-06): native Windows 11 variable face with crisp ClearType/grayscale metrics, zero bundled font weight, and automatic harmony with OS Settings controls.
- Numerals: OpenType tabular figures (`tnum`) on clocks, countdowns, and media progress timestamps so digits never jitter horizontally as seconds tick.
- Scale inside the Island:
  - Clock / standby: `12.5px` SemiBold
  - Compact lyric / toast title: `12.5px` Medium
  - Expanded heading / prayer arrival: `14px` SemiBold
  - Secondary metadata: `11.5px` Regular

## Radius Hierarchy (R-11)

- Collapsed pill, preview, and split-pill: full capsule (`height / 2`) for compact edge-anchored status.
- Expanded panel: `24px` rounded rectangle so dense rows, tabs, and lyrics sit comfortably inside the frame.
- Inner buttons and artwork thumbnails: `10px` (artwork) and `8px` (buttons/rows) to differentiate nested controls from the outer shell.

## Motion (R-19)

- Physics: critically damped spring (`stiffness = 320.0`, `damping = 28.0`) driving pill width, height, corner radius, and split-pill offset.
- Trigger-only: no idle bounce, glow pulse, or floating loops. Equalizer bars animate only while audio is actively playing.
- Zero-CPU idle: render timer runs at 16ms only while springs are moving or playback equalizer is active, and stops completely once settled.
- Reduced motion: honors Windows `SPI_GETCLIENTAREAANIMATION` and optional `config.toml` override, snapping geometry immediately and freezing equalizer bars.

## Interaction & States (R-26, R-27, R-32, R-39)

- Click-through: `WM_NCHITTEST` returns `HTCLIENT` solely inside the rendered pill geometry; everything outside passes directly to Chrome/Edge tabs underneath.
- Anti-misclick hover: 200ms hover delay before shifting from `Standby` to compact `Preview`; fast cursor sweeps do not expand.
- Keyboard: `Win+Alt+I` expands with focus; `Tab` / `Shift+Tab` moves a visible 2px `#34D399` focus ring; `Enter` / `Space` activates; `Esc` collapses.
- Data states: Lyrics, Prayer Times, and Notifications each render explicit Empty, Loading, and Error states with a clear next action.
- Status dot: the `#34D399` indicator dot appears in `Standby` only when media playback or a prayer countdown is genuinely active.

## Identity & Copy Rules

- Name: **Lily-Land**
- Language: concise Bahasa Indonesia UI copy for user-facing labels.
- No emoji in UI text, no em dashes, and no marketing buzzwords.

## Dashboard (On-Demand Control Window)

Design Read: Windows 11 desktop control surface for daily personal configuration, warm alabaster editorial utility style, dial `ENERGY 1 / RHYTHM 2 / MOTION 1`.

| Role | Token | Hex | Against | Purpose (R-31) |
|---|---|---|---|---|
| Canvas | `DASH_BG` | `#F7F6F2` | window | Calm warm paper base that separates cleanly from dark wallpapers without harsh pure white glare |
| Navigation rail | `DASH_SIDEBAR` | `#EFEEE9` | `#F7F6F2` | Gentle tonal step distinguishing persistent navigation from active page content |
| Card surface | `DASH_CARD` | `#FFFFFF` | `#F7F6F2` | Elevates grouped toggles and style previews using crisp 1px borders instead of heavy shadows |
| Hairline divider | `DASH_BORDER` | `#E2E0D8` | `#FFFFFF` | Separates sibling toggle rows inside one grouped card |
| Control border | `DASH_CONTROL_BORDER` | `#87847B` | `#FFFFFF` | Meets WCAG 1.4.11 (`>= 3.0:1`) on inactive toggle tracks and text input frames |
| Primary ink | `DASH_INK` | `#141413` | `#F7F6F2` | Headings, active switches, selected style border, and primary action button fill |
| Text on dark | `DASH_INK_ON_DARK` | `#FAF9F6` | `#141413` | Label inside the primary `Buka Island` button |
| Secondary ink | `DASH_INK_SECONDARY` | `#52504A` | `#FFFFFF` | Row descriptions and inactive sidebar items |
| Muted metadata | `DASH_INK_MUTED` | `#636059` | `#EFEEE9` | Version stamp and prayer schedule source tag |
| Active status / focus | `DASH_ACCENT_EMERALD` | `#0F766E` | `#FFFFFF` | Next prayer highlight, active status dot, and 2px keyboard focus ring |
| Warning banner | `DASH_WARN_BG` / `DASH_WARN_TEXT` | `#FEF3C7` / `#92400E` | pair | Actionable notice when Sparse Package notification permission is missing |
| Error text | `DASH_ERROR_TEXT` | `#B91C1C` | `#FFFFFF` | Network or config validation errors |

- Rendering: Direct2D `ID2D1HwndRenderTarget` with DirectWrite `Segoe UI Variable`, blended native Windows 11 titlebar via `DwmSetWindowAttribute`, and embedded Win32 `EDIT` controls solely for text typing.
- Zero idle overhead: when closed (`WM_CLOSE` / `Esc`), GPU render target and child controls are destroyed immediately. Auto-start passes `--minimized` so boot stays quiet in tray.
- No fake tabs or promotional items: every sidebar entry maps directly to a working Phase 1 feature (`Dynamic Island`, `Musik & Lirik`, `Jadwal Sholat`, `Notifikasi`, `Panduan`).
