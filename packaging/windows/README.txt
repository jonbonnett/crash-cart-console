Crash Cart Console for Windows
==============================

A portable app: there's nothing to install. Keep "Crash Cart Console.exe" anywhere, even
on a USB stick, and double-click it. Windows 10 or 11. Use the arm64 download on Windows on Arm PCs (Snapdragon, Surface Pro X
and similar) and the x64 one everywhere else.

The first time you open it, Windows SmartScreen may say it "protected your PC", because the
app isn't signed. Select "More info", then "Run anyway".

1. The dongle's support files
   The dongle needs usbip.fgz (and optionally cc.fc5), which come with the vendor's own app
   and aren't included. Put them next to the .exe (or in a "data" folder beside it), or
   choose their folder in Settings > Advanced > Dongle files.

2. The USB driver (once per PC)
   If StarTech's own "USB Crash Cart Adapter" app is installed, there's nothing to do: this
   app uses StarTech's driver, and both apps work with the dongle (one at a time).
   Otherwise the dongle needs Windows' own WinUSB driver. WinUSB is part
   of Windows, so nothing needs downloading. The easy way: plug the dongle in, open
   Settings > Advanced and select Install driver, then allow the change. By hand:
   - Plug in the dongle, right-click Start and open Device Manager.
   - Find the dongle. With the vendor's driver it's "Analog VGA with USB/PS2 Adapter" under
     "Digital Crash Carts"; otherwise look under "Other devices" or "Universal Serial Bus
     controllers". To check, open it and look at Details >
     Hardware Ids for VID_152A&PID_8460.
   - Right-click it > Update driver > Browse my computer for drivers > Let me pick from a
     list of available drivers on my computer.
   - Select Have Disk > Browse, open C:\Windows\INF\winusb.inf, and select OK.
   - Pick "WinUsb Device", select Next, and Yes on the warning.
   - Unplug and replug the dongle.
   If WinUsb Device isn't offered: right-click the dongle > Uninstall device, tick "Attempt
   to remove the driver for this device", replug it, and repeat the steps above.
   This works on every Windows 10/11 PC, including Windows on Arm, where Zadig can't install
   drivers. On x64 PCs Zadig (https://zadig.akeo.ie) also works: Options > List All Devices,
   pick 152A 8460, WinUSB, Replace Driver.
   The vendor's own Windows app may not work with the dongle after this. To go back, open
   the dongle in Device Manager and choose Uninstall device, then replug it.

3. Use
   Plug the dongle into the server's VGA and USB ports and into this PC; the server's screen
   appears. Click the picture to type on the server: every key goes to it, including the
   Windows key and Alt+Tab. Press Ctrl+Alt+Shift to get the keyboard and mouse back.
   F11 switches full screen on and off.

Settings are saved in "Crash Cart Console settings.txt" next to the .exe when that folder
can be written to, otherwise in %APPDATA%\Crash Cart Console.
