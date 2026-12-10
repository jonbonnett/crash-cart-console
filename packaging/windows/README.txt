Crash Cart Console for Windows
==============================

A portable app: there's nothing to install. Keep "Crash Cart Console.exe" anywhere, even
on a USB stick, and double-click it. Windows 10 or 11 (x64; Windows 11 on Arm runs it too).

The first time you open it, Windows SmartScreen may say it "protected your PC", because the
app isn't signed. Select "More info", then "Run anyway".

1. The dongle's support files
   The dongle needs usbip.fgz (and optionally cc.fc5), which come with the vendor's own app
   and aren't included. Put them next to the .exe (or in a "data" folder beside it), or
   choose their folder in Settings > Advanced > Dongle files.

2. The USB driver (once per PC)
   Windows only lets this app use the dongle once it has the WinUSB driver:
   - Download Zadig from https://zadig.akeo.ie and run it.
   - Choose Options > List All Devices, and pick the device with USB ID 152A 8460.
   - Choose WinUSB as the driver and select Replace Driver (or Install Driver).
   The vendor's own Windows app may not work with the dongle after this.

3. Use
   Plug the dongle into the server's VGA and USB ports and into this PC; the server's screen
   appears. Click the picture to type on the server: every key goes to it, including the
   Windows key and Alt+Tab. Press Ctrl+Alt+Shift to get the keyboard and mouse back.
   F11 switches full screen on and off.

Settings are saved in "Crash Cart Console settings.txt" next to the .exe when that folder
can be written to, otherwise in %APPDATA%\Crash Cart Console.
