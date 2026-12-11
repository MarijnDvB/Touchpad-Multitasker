# Sweep: GNOME-achtige overview voor Windows 11

Sweep vervangt Windows Taakweergave door een overview zoals de Activities overview van GNOME (Ubuntu):
- Een swipe met 3 vingers omhoog op de touchpad schuift de overview **traploos** open. De animatie volgt de vingers 1:1, je kunt halverwege stoppen of terugschuiven. Loslaten laat het via een spring-animatie openklappen of dichtvallen.
- Vensters houden hun echte verhoudingen en relatieve grootte (geen tegels van gelijke grootte).
- **Geen rand, geen titelbalk.** Alleen de vensterinhoud met afgeronde hoeken en een zachte schaduw.
- Kruisje om te sluiten en de titel verschijnen **alleen bij hover**.
- Rustige achtergrond: gedimde, geblurde wallpaper.

Het doel is een **strak, soepel gevoel**. Bij elke keuze gaan visuele rust en vloeiendheid voor op features.

---

## Werkwijze (belangrijk)

Je werkt **zelfstandig**. De gebruiker wil niet steeds om feedback gevraagd worden.

1. **Vraag niets dat je zelf kunt beslissen.** Kies een redelijke oplossing, schrijf de keuze in één regel in `DECISIONS.md` en ga door.
2. **Werk de milestones hieronder op volgorde af**, zonder tussendoor te stoppen. Na elke milestone: `cargo fmt`, `cargo clippy` (warnings oplossen), `cargo build --release` moet slagen, daarna een git-commit `M<n>: <korte omschrijving>` en **direct pushen**. Tussentijdse commits en pushes binnen een milestone mogen ook.
3. **Regel je omgeving zelf.** Ontbreekt er iets (Rust/rustup, MSVC Build Tools, git, GitHub CLI), installeer het dan zelf met `winget` of `rustup`. Vraag de gebruiker alleen iets als een installatie echt zijn handeling vereist (bijvoorbeeld inloggen met `gh auth login`).
4. **Verifieer zoveel mogelijk zelf** voordat iets naar de gebruiker gaat. Gebruik de debugflags (zie "Zelf verifiëren"), lees logs en bekijk zelf de PNG-dumps van de overview.
5. **Wat alleen de gebruiker kan testen** (hoe het gebaar aanvoelt, echte touchpad-input, visuele beoordeling op het scherm) zet je als korte checklist-items in `TESTING.md` per milestone. **Ga daarna gewoon door** met de volgende milestone. Niet wachten.
6. **Stop alleen** als:
   - alle milestones af zijn, of
   - je na 3 echt verschillende aanpakken nog steeds vastzit op iets blokkerends. Beschrijf dan kort wat je hebt geprobeerd en wat je nodig hebt.
7. **Tests: licht houden.** Alleen unit tests voor pure logica (layout, gesture state machine, spring/interpolatie, HID-parsing met byte-fixtures). Geen UI-tests, geen integratietests, geen mocks van Win32. Snel en klein.
8. Houd aan het eind één overzicht bij in `TESTING.md`: wat de gebruiker moet instellen en wat hij moet nalopen.
9. **Krijg je feedback van de gebruiker** (bijvoorbeeld uit TESTING.md), verwerk die dan zelfstandig op dezelfde manier: fixen, zelf verifiëren, commit, push.

---

## Git en GitHub

- Gebruik de GitHub CLI (`gh`). Is er nog geen remote, maak dan zelf een **private** repo aan: `gh repo create sweep --private --source . --remote origin --push`. Bestaat de naam al, kies dan `sweep-overview`.
- Is `gh` niet ingelogd, vraag de gebruiker dan één keer `gh auth login` te draaien en ga ondertussen lokaal door met committen. Push alles zodra het inloggen gelukt is.
- Werk op `main`. Kleine, duidelijke commits. Nooit force-pushen.
- Na M6: maak een GitHub release `v0.1.0` met de release-binary (`sweep.exe`) als asset (`gh release create`).
- Houd `README.md` actueel: wat het is, installatie (exe downloaden, Windows-instelling voor het 3-vinger-gebaar), config-opties.

---

## Stack

- **Rust** (stable), crate `windows` (officiële Microsoft bindings). Gebruik de nieuwste versie en zet zelf de juiste feature flags.
- **Rendering:** Direct3D 11 + Direct2D (`ID2D1DeviceContext`) + **DirectComposition** op een fullscreen, topmost, click-through-wanneer-dicht overlay-venster. Present met vsync zodat de frames gelijk lopen met de display.
- **Vensterinhoud:** **Windows.Graphics.Capture** (WGC), één `GraphicsCaptureSession` per venster, free-threaded frame pool. Frames als `ID2D1Bitmap1` via de DXGI surface.
- Overige crates: `anyhow`, `tracing` + `tracing-subscriber` + `tracing-appender` (log naar bestand), `serde` + `toml` (config), `image` (PNG-dumps).
- **Geen** webview/Tauri/Electron. Geen DWM Thumbnail API (te weinig controle over het uiterlijk).
- Per-monitor DPI aware v2 via een app-manifest (embed met `embed-resource` of `winres`).
- Release build zonder consolevenster (`windows_subsystem = "windows"`), debug build met console.

---

## Architectuur

```
src/
  main.rs            start, CLI-flags, logging, config laden
  app.rs             message loop, koppelt input -> gesture -> render
  config.rs          config.toml in %APPDATA%\Sweep (aanmaken met defaults als die ontbreekt)
  input/
    touchpad.rs      Raw Input registratie (RIDEV_INPUTSINK) voor HID usage page 0x0D, usage 0x05
    hid.rs           parsen van contacten (contact id, tip switch, X, Y, contact count) via HidP_* + preparsed data
    hotkey.rs        configureerbare sneltoets als alternatief voor het gebaar
  gesture.rs         PURE state machine: vingers -> progress (0..1) + velocity -> open/dicht beslissing
  anim.rs            PURE spring-physics, lerp van rects, easing
  windows_enum.rs    vensters ophalen en filteren
  layout.rs          PURE layout-algoritme
  capture.rs         WGC-sessies beheren, laatste frame cachen per HWND
  render/
    overlay.rs       overlay-venster + DirectComposition
    scene.rs         tekent achtergrond, vensters, hover-UI op basis van progress
  interaction.rs     hit-testing, hover, klikken, sluiten, activeren
  activate.rs        betrouwbaar een venster naar voren halen
```

**Houd de pure modules (`gesture`, `anim`, `layout`, `hid`-parsing) vrij van Win32-afhankelijkheden**, zodat ze eenvoudig te testen zijn.

---

## Technische details en valkuilen

### Touchpad
- Windows vangt 3-vinger-gebaren zelf af. De gebruiker moet in Instellingen > Bluetooth en apparaten > Touchpad > Bewegingen met drie vingers de optie **Vegen** op **Niets** zetten. Raw HID-data komt daarna nog wel binnen. Zet dit in `TESTING.md`.
- Precision touchpads sturen per report soms maar een deel van de contacten (hybrid mode). Combineer reports op basis van `Contact Count` in het eerste report van een frame.
- Normaliseer coördinaten met de logische min/max uit de HID-caps, zodat het gevoel niet afhangt van de resolutie van de touchpad.
- Gesture: start pas bij exact N vingers (config, standaard 3) en verticale beweging boven een kleine drempel. Progress = verticale afstand / configureerbare afstand (standaard ongeveer 35% van de touchpadhoogte). Omhoog opent, omlaag sluit (ook als de overview open is).
- Bij loslaten: open als `progress > 0.5` of als de opwaartse snelheid boven een flick-drempel ligt. Spring vanaf de huidige progress **met behoud van de huidige snelheid**.

### Vensters ophalen
- `EnumWindows`, filter op: zichtbaar, niet cloaked (`DWMWA_CLOAKED`, filtert ook andere virtuele bureaubladen), geen `WS_EX_TOOLWINDOW`, geen owner (of wel `WS_EX_APPWINDOW`), afmeting groter dan 0, niet het eigen overlay-venster.
- Echte rect via `DWMWA_EXTENDED_FRAME_BOUNDS` (geen onzichtbare resize-randen).
- Geminimaliseerde vensters: WGC levert daarvan geen frames. Gebruik het laatst gecachte frame, anders het app-icoon op een neutraal vlak met de verhouding van de herstelde rect (`GetWindowPlacement`).

### Capture
- Zet `IsBorderRequired = false` (vraag eerst `GraphicsCaptureAccess::RequestAccessAsync(Borderless)` aan) en `IsCursorCaptureEnabled = false`. Anders krijg je de gele capture-rand.
- Start de sessies zodra het gebaar begint (vingers neer), niet pas bij het openen, zodat er direct frames zijn. Houd ze een paar seconden na sluiten warm en ruim daarna op.
- Cache per HWND het laatste frame zodat het openen nooit leeg begint.
- Vensters die als administrator draaien (UIPI) kun je niet sluiten of activeren vanuit een niet-elevated proces. Toon ze wel, en log het netjes als een actie mislukt.

### Layout (GNOME-stijl)
- Invoer: lijst rects + beschikbaar gebied (werkgebied van de monitor min marges). Uitvoer: doelrect per venster.
- Verdeel in rijen. Kies het aantal rijen dat de **grootste gemeenschappelijke schaal** oplevert.
- **Eén schaalfactor voor alle vensters**, zodat relatieve groottes behouden blijven. Nooit opschalen boven 1.0.
- Sorteer om bewegingen te beperken: vensters in de volgorde van hun huidige positie (eerst y, dan x per rij), zodat ze ongeveer in de richting van hun echte plek schuiven.
- Rijen en vensters gecentreerd, ruimte ertussen configureerbaar.
- Unit tests: 1 venster, veel vensters, extreem brede/hoge vensters, niets overlapt, alles binnen het gebied, schaal ≤ 1.

### Rendering en animatie
- Per frame: `progress` (0..1) bepaalt alles. Per venster een lerp van de echte rect naar de doelrect. Achtergronddimming en blur gaan mee met `progress`.
- Vensters: afgeronde hoeken (standaard 12 px, config) via een rounded-rect geometry clip, zachte schaduw (D2D Shadow effect, gecachet per grootte).
- Achtergrond: wallpaper (`IDesktopWallpaper` of `SPI_GETDESKWALLPAPER`), Gaussian blur + dim, eenmalig berekend en gecachet.
- Overlay alleen zichtbaar en klikbaar bij `progress > 0`. Bij 0 volledig verbergen (`WS_EX_TRANSPARENT` + niet zichtbaar), zodat er geen input wordt geblokkeerd.
- Bij 0 < progress < 1 tijdens het gebaar: geen hover-UI tonen.

### Interactie
- Hover over een venster: lichte highlight (subtiele schaalvergroting of een zachte lichte rand van 2 px, **geen** dikke rand), titel eronder, rond kruisje rechtsboven dat infadet.
- Klik op het kruisje: `PostMessage(WM_CLOSE)`, venster weg met een korte fade/schaalanimatie, layout animeert naar de nieuwe posities.
- Klik op een venster: overview sluit met de animatie omgekeerd, dat venster komt naar voren (in `activate.rs`: de bekende `AllowSetForegroundWindow`/Alt-toets truc of `AttachThreadInput`, kies wat betrouwbaar werkt).
- Klik op lege ruimte, `Esc`, of een swipe omlaag: sluiten.

---

## Zelf verifiëren (debugflags)

Bouw deze vroeg, zodat je zelf kunt controleren zonder de gebruiker:

- `--list-windows`: print gefilterde vensters (titel, proces, rect, cloaked, minimized) en stopt.
- `--dump-layout <out.png>`: berekent de layout voor de huidige vensters en tekent rechthoeken met titels naar PNG. Bekijk deze PNG zelf.
- `--dump-overview <out.png>`: rendert de volledige overview (met echte captures, achtergrond, hoeken, schaduwen) offscreen bij progress 1.0 naar PNG. Met `--progress 0.5` ook tussenstanden. **Bekijk deze PNG's zelf** om visuele fouten te vinden vóór je iets aan de gebruiker vraagt.
- `--log-touchpad`: logt de geparste contacten en de gesture-state naar het logbestand.
- Logbestand: `%APPDATA%\Sweep\logs\`.

---

## Milestones

- **M0 Basis:** cargo-project, manifest (DPI), logging, config met defaults, `.gitignore`, `DECISIONS.md`, `TESTING.md`. Git init.
- **M1 Vensters + layout:** `windows_enum.rs`, `layout.rs` + unit tests, `--list-windows`, `--dump-layout`. Bekijk de dump zelf.
- **M2 Overlay + animatie:** overlay-venster met D3D11/D2D/DirectComposition, hotkey opent/sluit met spring-animatie, vensters nog als egale rounded rects. `anim.rs` + tests.
- **M3 Capture:** WGC borderless, echte vensterinhoud met afgeronde hoeken en schaduw, wallpaper blur/dim, `--dump-overview`. Bekijk de dumps zelf (ook bij progress 0.25/0.5/0.75).
- **M4 Touchpad:** Raw Input + HID-parsing (+ tests met byte-fixtures), `gesture.rs` (+ tests), progress gestuurd door de vingers, flick-detectie, `--log-touchpad`.
- **M5 Interactie:** hover (titel, kruisje), sluiten, activeren, lege klik/Esc/swipe omlaag.
- **M6 Afwerking:** cleanup van capture-sessies, multi-monitor (overview per monitor met de vensters van die monitor), autostart-optie (registry Run key via config), tray-icoon met Afsluiten en Config openen, README.
- **M7 (optioneel, alleen als M0 tot en met M6 af zijn):** zoekbalk waarin je direct kunt typen om vensters te filteren op titel/proces.

Na M6 (of M7): stop en geef een korte samenvatting met wat er werkt, wat bekend niet werkt, en verwijs naar `TESTING.md`.

---

## Codestijl

- Kleine modules, duidelijke namen, geen onnodige abstracties.
- `unsafe` alleen rond Win32-aanroepen, in kleine functies met een korte `// SAFETY:` comment.
- Geen panics in de message loop: fouten loggen en doorgaan.
- Alle tunables (vingers, afstand, drempels, spring stiffness/damping, hoekradius, spacing, dim, blur, hotkey) in `config.toml`, niet hardcoded.
