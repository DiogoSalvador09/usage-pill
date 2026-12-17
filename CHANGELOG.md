# Changelog

## [1.2.2] - 2026-12-17

### Fixed
- The pill no longer gets buried under the taskbar. Clicking the taskbar or opening Start used to cover it until restart; it now comes back on top straight away.

## [1.2.1] - 2026-12-17

### Fixed
- The pill no longer disappears when your 5-hour window resets. It shows 0% instead, including when the last reading is older than the reset.

## [1.2.0] - 2026-12-17

- New **Size** row in the right-click menu: Small (the old size), Medium, Large and Extra large. Each click steps the pill up one size and the menu stays open so you can keep clicking. The hover bubble grows with it, and the choice is remembered after a restart.

## [1.1.5] - 2026-12-17

- The pill no longer disappears when it can't get a fresh number (Claude Code's login expired, or the server is rate limiting). It keeps the last number, dimmed, until that 5-hour window resets. Hover to see how old it is.
- The reset time in the hover bubble now counts down instead of staying at the value from the last reading.

## [1.1.4] - 2026-12-16

- Back to the Sussurro-style glass. The liquid glass look and its light/dark switching are removed, so the pill no longer reads the screen behind it.
- Keeps the smaller size, the tray icon and the rate-limit handling.

## [1.1.3] - 2026-12-16

- Fixed the pill getting stuck on white glass over a dark background: it now checks the screen just outside its own edges, because Windows includes the pill itself in screen copies. Switches in about a tenth of a second.

## [1.1.2] - 2026-12-16

- Tray icon with the Claude logo: click it to turn the pill off or on (remembered after a restart), right-click for the menu, hover for your current usage.
- "Show pill" in the right-click menu does the same.
- Switches between dark and white glass much faster (checks 3 times a second and right after you drag it), using the area directly behind the pill.
- Rate limits: when the server answers "retry after 0", the pill still backs off (4, 8, 16 minutes) instead of asking again every 30 seconds.

## [1.1.1] - 2026-12-16

- The pill is 15% smaller (24 px tall).
- When Anthropic's usage server says "too many requests", the pill now waits as long as it asks (or backs off up to 16 minutes) and keeps showing the last number instead of hiding.
- Checks usage every 2 minutes instead of every minute.
- Remembers the last reading, so a restart shows it at once without asking the server again.

## [1.1.0] - 2026-12-16

- New liquid glass look: clear glass with a bright line along the top, a sheen, lighter edges, a soft shadow and a warm glow behind the Claude logo.
- On bright wallpapers the pill switches to white glass with dark text, and back again on dark ones.
- Numbers use Bahnschrift SemiBold.

## [1.0.0] - 2026-12-16

First release.

- A small glass pill with the Claude logo and the share of your 5-hour limit you have used.
- Hidden while usage is under 1%. Fades in once you start using Claude.
- The number turns amber at 80% and red at 95%.
- Hover for the reset time and your weekly usage. The bubble opens on whichever side fits on the screen.
- Drag it anywhere; it remembers where you put it.
- Right-click menu: Hide for 1 hour, Start with Windows, Quit.
- Installs itself to `%LOCALAPPDATA%\Programs\UsagePill`, no administrator rights needed.
- Updates itself from GitHub Releases: when there is a new version, the right-click menu shows "Update to vX.Y.Z".

[1.1.5]: https://github.com/DiogoSalvador09/usage-pill/releases/tag/v1.1.5
[1.1.4]: https://github.com/DiogoSalvador09/usage-pill/releases/tag/v1.1.4
[1.1.3]: https://github.com/DiogoSalvador09/usage-pill/releases/tag/v1.1.3
[1.1.2]: https://github.com/DiogoSalvador09/usage-pill/releases/tag/v1.1.2
[1.1.1]: https://github.com/DiogoSalvador09/usage-pill/releases/tag/v1.1.1
[1.1.0]: https://github.com/DiogoSalvador09/usage-pill/releases/tag/v1.1.0
[1.0.0]: https://github.com/DiogoSalvador09/usage-pill/releases/tag/v1.0.0
