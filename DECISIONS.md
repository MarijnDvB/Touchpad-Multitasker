# Beslissingen

Eén regel per keuze, in de volgorde waarin ze zijn gemaakt.

- `windows` crate 0.101 (nieuwste); `toml` 0.9; `image` alleen met PNG-feature.
- Manifest + icoon via `embed-resource` (res/sweep.rc); PerMonitorV2 DPI-awareness.
- Config staat in `%APPDATA%\Sweep\config.toml`; ontbrekende velden krijgen defaults, ongeldige waarden worden geclampt.
- Logs: dagelijks roterend in `%APPDATA%\Sweep\logs\sweep.<datum>.log`, max 7 bestanden; level via env `SWEEP_LOG`.
- Standaard-sneltoets `Ctrl+Alt+Space` (Win+Tab is door Windows gereserveerd voor RegisterHotKey).
- `settings.json` (lokale Claude-instellingen) staat in `.gitignore`.
