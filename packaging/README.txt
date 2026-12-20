SC-Holo
=======

A free, unofficial companion app for Star Citizen. It shows the ship you're
flying as a live hologram on a Looking Glass Go, or on an ordinary monitor:

  - hull health as a colour tint (white, then orange, red, dark red)
  - a shield bubble shaped around the hull, one section per shield face,
    that dims as each face weakens and ripples when it's hit
  - a warning outline, the nose tilting and the ship shaking with G-force
    and gunfire, dimming when power is off, and a flash when destroyed

It only displays information. It never sends anything to the game, never
presses keys and gives no gameplay advantage.

SC-Holo is an independent fan project. It is not endorsed by, supported by or
affiliated with Roberts Space Industries or Cloud Imperium Games. Star Citizen
is a trademark of Cloud Imperium Rights LLC. See NOTICE.txt.


What you need
-------------
  - Windows 10 or 11, 64-bit, with a graphics card that supports OpenGL 3.3
  - An internet connection the first time each ship is shown (its 3D model is
    downloaded from the RSI website and kept on your PC)
  - For the 3D hologram: a Looking Glass Go with Looking Glass Bridge installed
    (lookingglassfactory.com). Without one, the ship is shown in a normal window.
  - For live data: Star Citizen with Game Telemetry turned on (below). Without
    it you can still pick ships and watch the built-in demo.


Getting started
---------------
1. Unzip this folder somewhere you can write to, such as Documents or the
   Desktop (not Program Files). Everything SC-Holo saves stays in this folder.
2. Plug in the Looking Glass Go, if you have one, and start Looking Glass Bridge.
3. Double-click sc-holo.exe.
   Windows may say "Windows protected your PC", because the app isn't signed.
   Click "More info", then "Run anyway".
4. The first time, it downloads the RSI Perseus to show. Click "Play demo" to
   see a 4-minute scripted fight, with Pause, Restart and Stop.
5. Press F1 at any time for every key and setting.

Using it with Star Citizen
  a. In the game: Options > Comms, FOIP, VR & Head Tracking. Set
     Game Telemetry to Yes and copy the Game Telemetry Passphrase.
     (Game Telemetry Actions can stay off; SC-Holo doesn't use them.)
  b. Paste the passphrase into the box in SC-Holo's panel and click Connect.
  c. Fly. SC-Holo follows whichever ship you're in.

On a normal monitor
  Press F11, or click "Monitor mode", to fill the screen with the ship.
  Press F11 or Esc to go back. A second monitor works well for this.


Your data
---------
  - Game data: SC-Holo reads the game's telemetry from your own PC only
    (127.0.0.1, port 2942). It is used to draw the hologram and is not stored
    or sent anywhere.
  - Passphrase: saved only in sc-holo.local.toml in this folder. Never sent
    anywhere except to the game on your PC. Delete that file to forget it.
  - Ship list and models: fetched from robertsspaceindustries.com (the public
    ship pages) and saved in the "models" folder. RSI sees ordinary web
    requests for those files; no account or login is used.
  - sc-holo.log in this folder records what the app did for troubleshooting.
    It never contains the passphrase. It's replaced each time the app starts.
  - Nothing else is collected, and nothing is sent to the author.

To uninstall, close SC-Holo and delete this folder.


Limitations
-----------
  - Windows only. One copy at a time can drive the Looking Glass Go.
  - Ship models come from RSI's website; a few ships don't have one yet.
  - Shield layouts are learned the first time you fly each ship; until then
    the hologram assumes four faces.
  - Game updates can change the telemetry. If live data stops working after a
    patch, check for a new SC-Holo version.


Support and privacy contact
---------------------------
  Questions, problems, bug reports and privacy requests:
  https://github.com/AwesomeDawson-hub/sc-holo/issues
  (Please don't post your telemetry passphrase or anything private there.
  For a privacy matter you'd rather not post publicly, open an issue asking
  for a private contact.)

Ship models and Star Citizen material are the property of Cloud Imperium
Games and are used for personal, non-commercial display only. They are not
included in this download; your copy of SC-Holo fetches them for you.
