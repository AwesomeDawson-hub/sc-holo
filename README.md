# SC-Holo

### [⬇ Download SC-Holo for Windows](https://github.com/AwesomeDawson-hub/sc-holo/releases/latest/download/SC-Holo-windows.zip)

Unzip it, open the folder inside and double-click **`sc-holo.exe`**.
(The green **Code → Download ZIP** button gives you the source code, not the app.)

A free, unofficial companion app for **Star Citizen** that shows the ship you're flying as a live
hologram on a **Looking Glass Go**, or on an ordinary monitor.

- Hull health as a colour tint (white, then orange, red, dark red)
- A shield bubble shaped around the hull, one section per shield face, that dims as each face
  weakens and ripples when it's hit
- Warning outline, the nose tilting and the ship shaking with G-force and gunfire, dimming when
  power is off, and a flash when the ship is destroyed
- A built-in 4-minute demo fight (Play, Pause, Restart) to try it without the game

It only displays information: it never sends anything to the game, never presses keys and gives
no gameplay advantage.

> SC-Holo is an independent fan project. It is not endorsed by, supported by or affiliated with
> Roberts Space Industries or Cloud Imperium Games. Star Citizen is a trademark of Cloud Imperium
> Rights LLC.

## Download and run

1. [Download SC-Holo-windows.zip](https://github.com/AwesomeDawson-hub/sc-holo/releases/latest/download/SC-Holo-windows.zip)
   (also on the [Releases](https://github.com/AwesomeDawson-hub/sc-holo/releases/latest) page) and
   unzip it somewhere you can write to (Documents or the Desktop, not Program Files).
2. Optional: plug in a Looking Glass Go and start
   [Looking Glass Bridge](https://lookingglassfactory.com). Without one, the ship is shown in a
   normal window; press **F11** to fill the screen.
3. Double-click `sc-holo.exe`. Windows may warn that the app isn't signed: click
   **More info**, then **Run anyway**.
4. Press **F1** for every key and setting.

For live data, turn on Game Telemetry in Star Citizen (Options > Comms, FOIP, VR & Head
Tracking), copy the Game Telemetry Passphrase and paste it into the box in SC-Holo's panel.

**Needs:** Windows 10 or 11 (64-bit), a graphics card with OpenGL 3.3, and an internet
connection the first time each ship is shown.

## What it does with your data

Read this before installing.

- **Game telemetry** is read only from your own PC (127.0.0.1, port 2942), used to draw the
  hologram, and not stored or sent anywhere.
- **Your passphrase** is saved only in `sc-holo.local.toml` next to the app, and is never sent
  anywhere except to the game on your PC. Delete that file to forget it.
- **Ship list and 3D models** are fetched from robertsspaceindustries.com and saved in the
  `models` folder next to the app. No account or login is used.
- **`sc-holo.log`** next to the app records what it did, for troubleshooting. It never contains
  the passphrase.
- Nothing else is collected, and nothing is sent to the author.

Uninstall by deleting the folder.

## Limitations

- Windows only; one copy at a time can drive the Looking Glass Go.
- A few ships have no 3D model on RSI's website yet.
- Shield layouts are learned the first time you fly each ship (four faces are assumed until then).
- Game updates can change the telemetry; check for a new version if live data stops working
  after a patch.

## Support and privacy

Questions, problems, bug reports and privacy requests:
[Issues](https://github.com/AwesomeDawson-hub/sc-holo/issues). Please don't post your
telemetry passphrase or anything private there. For a privacy matter you'd rather not post
publicly, open an issue asking for a private contact.

## Licences and notices

Built with the [Star Citizen SDK](https://github.com/cig-oss/starcitizen-sdk) telemetry client
(release sc-5.0.4) under the Star Citizen Developer Terms and Licence; the release zip includes
that licence and the SDK's notices. No Star Citizen artwork or ship models are included in this
repository or the download: the app fetches ship models onto each user's PC for personal display
only. The open-source libraries compiled into the app are listed, with their licences, in
`THIRD-PARTY-LICENSES.txt` in the zip. Looking Glass Bridge is a product of Looking Glass Factory and is not included.

## Building from source

Needs Rust (MSVC toolchain) and `protoc` on `PATH`.

```powershell
cargo build --release -p sc-holo --bin sc-holo
powershell -ExecutionPolicy Bypass -File scripts\package.ps1   # makes dist\SC-Holo-windows.zip
```
