# Sweep

Een overview zoals de Activities-overview van GNOME, voor Windows 11.

Veeg met drie vingers omhoog over je touchpad en al je vensters schuiven
traploos naast elkaar, over een wazige, gedimde versie van je bureaubladachtergrond.
De animatie volgt je vingers 1:1: je kunt halverwege stoppen of terugschuiven.
Laat je los, dan klapt de overview open of valt hij dicht.

- Vensters houden hun echte verhoudingen en onderlinge grootte.
- Geen randen of titelbalken: alleen de inhoud, met afgeronde hoeken en een zachte schaduw.
- Titel en sluitknop verschijnen pas als je eroverheen beweegt.
- Typ om vensters te filteren op titel of programma.
- Werkt per monitor: elke monitor toont zijn eigen vensters.

## Installatie

1. Download `sweep.exe` bij de nieuwste [release](../../releases) en zet hem ergens neer, bijvoorbeeld in `%LOCALAPPDATA%\Programs\Sweep\`.
2. Sweep zet het eigen 3-vinger-veeggebaar van Windows (Taakweergave) bij de eerste start automatisch uit. Daarvoor herstart Sweep Explorer één keer (de taakbalk knippert kort, open Verkenner-vensters sluiten). Het blijft uit, ook na Afsluiten; terugzetten kan met `sweep.exe --windows-swipe on`. Neemt Windows het gebaar toch nog over? Zet het dan handmatig uit:
   **Instellingen > Bluetooth en apparaten > Touchpad > Bewegingen met drie vingers > Vegen: Niets**.
3. Start `sweep.exe`. Er verschijnt een icoon in het systeemvak (rechtsonder).
4. Wil je dat Sweep automatisch start? Zet `autostart = true` in de config (zie hieronder).

Geen touchpad? De sneltoets **Win+Alt+Space** opent en sluit de overview ook.

## Gebruik

| Actie | Wat het doet |
|---|---|
| 3 vingers omhoog | overview openen (traploos) |
| 3 vingers omlaag | overview sluiten |
| Win+Alt+Space | openen/sluiten |
| Klik op een venster | dat venster naar voren halen |
| Kruisje of middelklik | venster sluiten |
| Typen | vensters filteren; Enter opent het eerste resultaat |
| Esc, of klik op lege ruimte | sluiten |

Het tray-icoon heeft een menu met **Overview openen**, **Config openen**, **Logmap openen** en **Afsluiten**.

## Configuratie

`%APPDATA%\Sweep\config.toml` wordt bij de eerste start aangemaakt. Wijzigingen
gaan in zodra je de overview de volgende keer opent.

| Optie | Standaard | Betekenis |
|---|---|---|
| `fingers` | `3` | aantal vingers voor het gebaar |
| `swipe_distance` | `0.35` | veegafstand voor volledig open, als deel van de touchpadhoogte |
| `start_threshold` | `0.025` | beweging voordat het gebaar begint |
| `flick_velocity` | `1.6` | snelheid (progress/s) die als flick telt |
| `hotkey` | `"Win+Alt+Space"` | sneltoets, bijv. `"Ctrl+Alt+Up"`; leeg = uit |
| `spring_stiffness` | `420.0` | stijfheid van de animatie |
| `spring_damping` | `41.0` | demping (2·√stiffness is kritisch gedempt) |
| `corner_radius` | `12.0` | hoekradius van vensters (DIP) |
| `spacing` | `32.0` | ruimte tussen vensters (DIP) |
| `margin` | `56.0` | marge rondom (DIP) |
| `dim` | `0.35` | verdonkering van de achtergrond (0..1) |
| `blur` | `28.0` | sterkte van de achtergrond-blur (DIP) |
| `shadow_blur` | `14.0` | zachtheid van de schaduw (DIP) |
| `shadow_opacity` | `0.45` | dekking van de schaduw (0..1) |
| `capture_keepalive_secs` | `5.0` | hoelang vensteropnames na het sluiten actief blijven |
| `autostart` | `false` | met Windows meestarten |
| `search` | `true` | zoekbalk tonen |
| `windows_swipe_off` | `true` | het 3-vinger-veeggebaar van Windows uitzetten (blijft uit; terug met `--windows-swipe on`) |

## Problemen oplossen

- Logs staan in `%APPDATA%\Sweep\logs\`. Start `sweep.exe --log-touchpad` om de touchpad-invoer te loggen.
- Vensters van programma's die als administrator draaien kunnen niet vanuit Sweep gesloten of geactiveerd worden (een Windows-beperking). Ze worden wel getoond.

### Debugflags

```
sweep.exe --list-windows                 # gefilterde vensters en monitoren
sweep.exe --dump-layout out.png          # layout als rechthoeken
sweep.exe --dump-overview out.png [--progress 0.5] [--hover N] [--monitor N] [--search tekst]
sweep.exe --log-touchpad                 # contacten en gesture-state naar de log
sweep.exe --windows-swipe status|off|on  # Windows' eigen 3-vinger-veeggebaar bekijken/uit/aan
```

## Bouwen

Rust (stable) met de MSVC-toolchain:

```
cargo build --release
```

Gebouwd met de `windows`-crate: Direct3D 11, Direct2D en DirectComposition voor
het tekenen, Windows.Graphics.Capture voor de vensterinhoud en Raw Input voor de
touchpad. Zie `DECISIONS.md` voor de ontwerpkeuzes en `TESTING.md` voor de
checklist.
