# Beslissingen

Eén regel per keuze, in de volgorde waarin ze zijn gemaakt.

- `windows` crate 0.101 (nieuwste); `toml` 0.9; `image` alleen met PNG-feature.
- Manifest + icoon via `embed-resource` (res/sweep.rc); PerMonitorV2 DPI-awareness.
- Config staat in `%APPDATA%\Sweep\config.toml`; ontbrekende velden krijgen defaults, ongeldige waarden worden geclampt.
- Logs: dagelijks roterend in `%APPDATA%\Sweep\logs\sweep.<datum>.log`, max 7 bestanden; level via env `SWEEP_LOG`.
- Standaard-sneltoets `Win+Alt+Space`: Win+Tab is gereserveerd door Windows, Ctrl+Alt+Space was op deze machine al bezet.
- `settings.json` (lokale Claude-instellingen) staat in `.gitignore`.
- Layout: rijen contiguous in (y, x)-volgorde, eerst verdeeld op breedte, daarna hill-climb op de rijgrenzen voor de grootste gemeenschappelijke schaal.
- Verticale tussenruimte is minstens titelhoogte + marge, zodat de titelpil onder elk venster past; onderste marge reserveert ruimte voor de titels van de laatste rij.
- Gedeelde module `model.rs` (Metrics in fysieke pixels, layoutgebied per monitor) wordt door de app en de PNG-dumps gebruikt.
- Gedeelde grafische basis in `render/gfx.rs`; de dumps renderen offscreen met dezelfde D2D-context.
- Rendering op de UI-thread: per monitor een swap chain met frame-latency-waitable (latency 1); de loop wacht met `MsgWaitForMultipleObjectsEx` op berichten óf een vrije frame, zodat input direct verwerkt wordt en frames op vsync lopen.
- Overlay beslaat het werkgebied (niet de taakbalk); de achtergrond is ondoorzichtig maar fadet in over de eerste 12% van progress, zodat er bij het begin geen harde sprong is (bureaublad-iconen verdwijnen zacht).
- Wndproc doet geen app-logica: gepostte berichten (hotkey, input, muis) worden in de loop afgehandeld, verzonden berichten (display/setting change) gaan via een kleine event-queue. Zo geen re-entrancy.
- Schaduw: één keer een geblurde rounded-rect gerenderd en als 9-slice getekend, in plaats van een cache per grootte (groottes veranderen elk frame tijdens de animatie).
- Vensterinhoud: bitmap-brush in een afgeronde rect met high-quality-cubic-interpolatie bij verkleinen (geen glinsteren).
- Hoekradius interpoleert van 8 DIP (Windows 11-vensterhoek) naar de config-radius.
- Geminimaliseerde vensters: komen op hun slot in met fade + schaal 0.85 → 1, omdat ze dicht niet zichtbaar zijn.
- Esc werkt via een tijdelijke globale hotkey zolang de overview open is (betrouwbaar, ook als de overlay geen focus heeft) en via WM_KEYDOWN.
- Activeren: leeg `SendInput`-muisevent (zoals PowerToys) + `SetForegroundWindow`, met `AttachThreadInput` als fallback; geen Alt-truc (dat opent menubalken).
- Bij sluiten zonder keuze krijgt het venster dat vóór openen focus had die terug.
