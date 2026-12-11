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
- Captures: frames worden per render-frame gepolld (`TryGetNextFrame`, nieuwste frame) en gekopieerd naar een eigen texture per HWND; die cache blijft bestaan na het stoppen van de sessies.
- Capture-sessies en app-iconen worden op worker-threads aangemaakt (≈40 ms per sessie); de animatie start direct met gecachte frames of het icoon. Bij het opstarten wordt WGC één keer opgewarmd.
- Captureframes hebben op Windows 11 exact de DWM-frame-bounds; `source_rect` cropt alleen als een frame de onzichtbare randen bevat (Windows 10-gedrag).
- Wallpaper: `IDesktopWallpaper` per monitor; bestaat dat pad niet (bijv. tools van derden zoals ASUS), dan `SPI_GETDESKWALLPAPER` (TranscodedWallpaper). Fill/Fit/Stretch/Center; Tile en Span worden als Fill getekend.
- App-icoon: jumbo-icoon uit de exe (`SHDefExtractIconW`), anders `WM_GETICON` met timeout.
- Hover: venster schaalt 1,5% op + zachte lichte rand van 2 px; titelpil eronder, rond kruisje rechtsboven.
- HID-velden worden gelezen met `HidP_GetUsageValue`/`HidP_GetUsages` (robuust over fabrikanten); de pure `hid.rs` doet de frame-assemblage (hybrid mode) en normalisatie, getest met report-sequenties als fixtures.
- Coördinaten worden genormaliseerd in eenheden van de touchpadhoogte (x én y gedeeld door het y-bereik), zodat horizontaal en verticaal vergelijkbaar zijn ongeacht de aspect ratio.
- Gesture: verankering op het moment dat de drempel gepasseerd wordt (geen sprong); omhoog als dicht en omlaag als open; de verkeerde richting of horizontaal geeft `Cancel` en wordt genegeerd tot het aantal vingers verandert.
- Releasesnelheid: helling van progress over de laatste 80 ms (robuust tegen de schok bij het optillen); flick boven `flick_velocity` (progress/s), anders `progress > 0.5`. De spring start met die snelheid.
- Bij vingers neer (exact N) worden vensters/layout al voorbereid en de captures async gestart, nog vóór er beweging is.
- Config wordt herladen bij het begin van een open-cyclus als het bestand gewijzigd is (sneltoets, gesture, visuals, autostart).
- Hover alleen als de overview (bijna) open is (progress > 0.95, geen vingers op de touchpad); hover-waarden animeren exponentieel (geen harde sprongen).
- Kruisje of middelklik op een venster: `WM_CLOSE`, venster fadet en krimpt licht, daarna schuift de layout. Bestaat het na 700 ms nog: heeft het een modale popup (bijv. "opslaan?"), dan sluit de overview en krijgt die popup de focus; anders komt het venster gewoon terug.
- Klikken handelen pas af bij loslaten op hetzelfde doel als bij indrukken (geen per-ongeluk-acties tijdens het openen).
- Het aangeklikte venster wordt tijdens de sluitanimatie bovenop getekend en meteen geactiveerd, zodat de echte z-order klopt als de overlay verdwijnt.
