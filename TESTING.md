# Testen

Wat alleen jij op je eigen machine kunt nalopen. Per milestone kort.

## Eenmalig instellen

- Instellingen > Bluetooth en apparaten > Touchpad > **Bewegingen met drie vingers** > **Vegen**: zet op **Niets**.
  (Anders vangt Windows het gebaar zelf af.)

## M0 Basis

- [ ] `sweep.exe` starten maakt `%APPDATA%\Sweep\config.toml` en een logbestand in `%APPDATA%\Sweep\logs\`.

## M1 Vensters + layout

- [ ] `sweep.exe --list-windows` in een terminal toont je open vensters (geen onzichtbare/systeemvensters).

## M2 Overlay + animatie

- [ ] `Win+Alt+Space` opent de overview met een vloeiende spring-animatie, nog eens drukken sluit hem.
- [ ] `Esc` sluit; daarna heeft het venster van daarvoor weer focus.
- [ ] De taakbalk blijft zichtbaar en bruikbaar; als de overview dicht is, wordt er geen klik geblokkeerd.

## M3 Capture

- [ ] In de overview zie je de echte vensterinhoud, zonder gele rand, met afgeronde hoeken en een zachte schaduw.
- [ ] De achtergrond is je eigen wallpaper, wazig en gedimd.
- [ ] Geminimaliseerde vensters tonen hun laatste inhoud of het app-icoon.
- [ ] Video/animaties in vensters lopen live door terwijl de overview open is.

## M4 Touchpad

- [ ] Met 3 vingers omhoog vegen schuift de overview traploos open; de vensters volgen je vingers 1:1.
- [ ] Halverwege stoppen en terugschuiven werkt; loslaten boven de helft klapt open, eronder valt hij dicht.
- [ ] Een korte snelle flick omhoog opent ook, zelfs als je maar een klein stukje veegt.
- [ ] Met de overview open: 3 vingers omlaag sluit hem.
- [ ] 2 vingers (scrollen) en 4 vingers doen niets met Sweep.
- [ ] Voelt de afstand goed? Anders `swipe_distance` in de config aanpassen (standaard 0.35 = 35% van de touchpadhoogte).
- Bij twijfel: start `sweep.exe --log-touchpad` en kijk in `%APPDATA%\Sweep\logs\` of er touchpad-regels verschijnen.

## M5 Interactie

- [ ] Met de muis over een venster: zachte lichte rand, titel eronder en een rond kruisje rechtsboven faden in.
- [ ] Kruisje sluit het venster; de andere vensters schuiven soepel naar hun nieuwe plek. Middelklik doet hetzelfde.
- [ ] Een venster met niet-opgeslagen werk: de "opslaan?"-vraag verschijnt vooraan.
- [ ] Klik op een venster: de overview sluit en dat venster staat vooraan (ook als het geminimaliseerd was).
- [ ] Klik op lege ruimte, `Esc` of 3 vingers omlaag: sluit.
- [ ] Vensters van programma's die als administrator draaien worden getoond; sluiten/activeren kan mislukken (staat dan in de log).

## M6 Afwerking

- [ ] Rechtsonder in het systeemvak staat het Sweep-icoon; rechtsklik toont het menu en **Afsluiten** stopt Sweep.
- [ ] **Config openen** opent `config.toml` in Kladblok; een wijziging (bijv. `dim = 0.6`) is zichtbaar bij de volgende keer openen.
- [ ] `autostart = true` in de config, en daarna één keer openen: na opnieuw aanmelden start Sweep vanzelf.
- [ ] Met een tweede monitor: elke monitor toont zijn eigen vensters.
- [ ] Na het sluiten blijft Sweep stil op de achtergrond (Taakbeheer: ~0% CPU).

## M7 Zoeken

- [ ] Open de overview en typ een deel van een venstertitel of programmanaam: alleen passende vensters blijven over, soepel geanimeerd.
- [ ] Backspace werkt; Enter haalt het eerste resultaat naar voren; Esc wist de zoektekst, nog een keer Esc sluit.

## Feedback: Windows neemt het gebaar over

- [ ] Sluit de oude Sweep (tray > Afsluiten) en start de nieuwe `target\release\sweep.exe`. Veeg met 3 vingers omhoog: alleen Sweep opent, Taakweergave niet meer.
- [ ] Neemt Windows het toch nog over: zet in Instellingen > Bluetooth en apparaten > Touchpad > Bewegingen met drie vingers **Vegen** op **Niets** (of meld je één keer af en weer aan).
- [ ] Sweep draait al en Explorer is opnieuw gestart: 3 vingers omhoog opent direct alleen Sweep, geen Taakweergave meer ervoor.
- [ ] Werkt het toch nog niet: meld je één keer af en weer aan.
- [ ] Windows-gebaar ooit terug willen: `sweep.exe --windows-swipe on`.

## Installer (v0.1.2)

- [ ] `SweepSetup-0.1.2.exe` dubbelklikken: Nederlandstalige wizard, geen admin-vraag, na Installeren draait Sweep.
- [ ] Startmenu bevat "Sweep"; Instellingen > Apps bevat "Sweep 0.1.2".
- [x] Verwijderen (zelf getest, stil): Sweep stopt, autostart, snelkoppeling, Apps-vermelding en de installatiemap zijn weg, het Windows-gebaar staat weer op 1 en Explorer is herstart; config blijft bewaard. Opnieuw installeren zet alles terug.
- [ ] Via Instellingen > Apps verwijderen met de gewone wizard: zelfde resultaat, en Taakweergave werkt weer met 3 vingers.
