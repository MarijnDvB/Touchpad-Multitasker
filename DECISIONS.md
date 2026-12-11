# Beslissingen

Eén regel per keuze, in de volgorde waarin ze zijn gemaakt.

- `windows` crate 0.101 (nieuwste); `toml` 0.9; `image` alleen met PNG-feature.
- Manifest + icoon via `embed-resource` (res/sweep.rc); PerMonitorV2 DPI-awareness.
- Config staat in `%APPDATA%\Sweep\config.toml`; ontbrekende velden krijgen defaults, ongeldige waarden worden geclampt.
- Logs: dagelijks roterend in `%APPDATA%\Sweep\logs\sweep.<datum>.log`, max 7 bestanden; level via env `SWEEP_LOG`.
- Standaard-sneltoets `Ctrl+Alt+Space` (Win+Tab is door Windows gereserveerd voor RegisterHotKey).
- `settings.json` (lokale Claude-instellingen) staat in `.gitignore`.
- Layout: rijen contiguous in (y, x)-volgorde, eerst verdeeld op breedte, daarna hill-climb op de rijgrenzen voor de grootste gemeenschappelijke schaal.
- Verticale tussenruimte is minstens titelhoogte + marge, zodat de titelpil onder elk venster past; onderste marge reserveert ruimte voor de titels van de laatste rij.
- Gedeelde module `model.rs` (Metrics in fysieke pixels, layoutgebied per monitor) wordt door de app en de PNG-dumps gebruikt.
- Gedeelde grafische basis in `render/gfx.rs`; de dumps renderen offscreen met dezelfde D2D-context.
