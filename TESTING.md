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
