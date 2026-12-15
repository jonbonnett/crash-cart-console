# Crash cart dongle protocol notes

Everything below was read from the original program's own code (its Python 2.7
modules were disassembled; its native libraries were decompiled). The app's code
(`src/proto.rs`, `src/usbdev.rs`, `src/console.rs`) is written from this sheet, not copied.

Sources: `vsproto` (protocol constants), `adapter` (device logic), `usbcon/*`
(USB layer), `mouse`, `vidcanvas`, `dover`, `actions`, `dialogs` (UI), and the
native `fbext_darwin.so` (video decoder) and `usbcon/iokitext.so` (macOS USB).

## USB identity and pipes
| What | Value | Source |
|---|---|---|
| Vendor id | 0x152A (5418, "DMTZ_VID") | `usbcon/interface` module consts |
| Product id | 0x8460 (33888, "CRASH_CART_PID") | `usbcon/interface` |
| Interface | 0 (claimed) | `usbcon/linusb device.__init__` |
| Commands out | bulk endpoint 0x04 ("PIPE_VSTREAM_OUT"), 1000 ms timeout | `usbcon/linusb write` |
| Replies in | bulk endpoint 0x83 ("PIPE_VSTREAM_IN"), up to 64 bytes | `linusb read`, `iokitext _devRead` 0x1a20 (size 0x40) |
| Video in | bulk endpoint 0x82 ("PIPE_VIDEO_IN"), 0xA0000-byte reads, retried on timeout | `iokitext _devReadVideo` 0x1f60 (ReadPipeTO, 1000/250 ms) |
| Max single transfer (Linux) | 16384 bytes | `linusb MAX_USBFS_BUFFER_SIZE` |

## Command letters (host -> dongle; first byte of every message)
`s` get status, `f` FPGA data, `w` firmware block, `k` key, `m` mouse,
`h` hot-plug (re-attach emulated keyboard/mouse), `p` auto-phase (retune),
`v` get versions, `g` start video stream, `y` set setting, `z` setting to
default, `u` save setting, `i` request full frame, `j` video-mode details,
`d` choose screen-size (DDC) list, `t` self test, `r` video engine reset,
`l` Linux host mode, `q` force relative mouse. (`vsproto` module)

## Reply letters (dongle -> host)
`S` status, `F` FPGA good, `X` FPGA bad (text), `W` firmware failed (text),
`P` auto-phase done (1 byte phase), `D` debug text (u16 arg + text),
`V` versions, `I` video-mode details, `T` self-test result. A 63-byte argument
is treated as bogus and dropped. (`adapter.rxHandler`)

## Message layouts (all big-endian, after the letter)
- Status `S`: `>6B2H3BHLB9s` = fpgaLoaded, fpgaPowered, kbdType, kmOkay,
  leds, noVideo, width u16, height u16, hz, pixPerClk, savedPos,
  ticks u16, words u32, fps, misc[9]. Bandwidth = words*16*1000/ticks bits/s.
  (`vsproto.mStatus`, `adapter.parseStatusMsg`)
- Misc settings index: 0 phase, 1 posX, 2 posY, 3 noise, 4 flatness,
  5 mouse disabled, 6 macOS mouse scaling, 7 mouse relative, 8 force relative.
  posX/posY are signed (>=128 means value-256).
- noVideo: 0 okay, 1 no video signal, 2 bad video mode, 3 DPMS standby,
  4 DPMS power down, 5 no power, 6 changing video, 7 authcode issue;
  99 = "unknown yet" after FPGA load.
- Key `k`: `>4B` = HID usage code, meta mask (always 0: modifiers are sent as
  their own HID keys 0xE0-0xE7), down 1/0, allUp 1 when no key remains held.
  (`adapter.sendKey`, `dover.keyEvent`)
- Mouse `m`: `>BB3h` = absMode, buttons (1 left, 2 right, 4 middle), x, y, dz.
  Absolute mode (the default) sends video-pixel coordinates inside the active
  area; relative sends dx, dy. Wheel dz = -(wx wheel rotation), 120 per notch.
  (`adapter.sendMouse` default absMode=True, `mouse.MouseState`, `vidcanvas.remapMouse`)
- Set setting `y`: `>BB` = index, value (negative + 256). Save `u` / default
  `z`: `>B` index. (`adapter.sendMiscValue/saveMiscValue/defaultMiscValue`)
- DDC `d`: one byte, index into (1280x1024, 1024x768, 1920x1200).
- Versions `V`: `>IB16s16s8s12s2B` = main stamp, FPGA rev, boot build,
  main build, serial, authcode, brand index, ddc choice (short replies padded).
- Mode details `I`: `>8H2BH2BI` = VCount, HTime, VWidth, HWidth, VActive,
  HActive, VBlank, HBlank, VidStatus, VidMode, adcPLL, vcoOther, adcMode, pixClk.
- Self test `T`: `>B30s30s` = failed, name, reason.

## Start-up sequence (`adapter.__init__`, `_initDevice`, `dover.statusChanged`)
1. Open, claim interface 0, start reply reader and video reader, wait 0.25 s.
2. On a Linux host wait 0.1 s and send `l`. Send `v` then `s`.
3. When status says the FPGA isn't loaded (and no load is running), load it.
4. When status reports video okay (noVideo 0) or a new mode, send `g`.
5. When the FPGA is powered and versions are still needed, send `v`.
6. If the firmware stamp in `cc.fc5` (big-endian u32 at byte 34) differs from
   the dongle's main stamp, the dongle's firmware is obsolete -> upgrade.

## FPGA load (`adapter.loadFpga`)
- Data: `usbip.fgz` (gzip; 149516 bytes unpacked, the expected size).
- Block size 507 bytes on a high-speed link, 507-448 = 59 on full speed.
- Each message `f` + `>HH` (sequence, length) + data padded to the block size,
  so 512 or 64 bytes total; sequence counts from 0; stop after the last block.
- Afterwards wait 2 s. Reply `F` = good (then send `s`), `X` = failed.

## Firmware upgrade (`adapter.sendFirmware`)
- 64-byte blocks: `w` + `>H` offset + 64 bytes; final message offset 65535
  with empty (zero) data. Progress shown every 512 bytes. Wait 1 s after.
  The original then shows "Installing firmware..." for 15 s.

## Video stream decoder (`fbext_darwin.so` `_ProcessVideoData` 0x1950, `_do_videoSink` 0xf10)
- Frame buffer up to 1920x1600, split in 16x16 tiles (tiles = ceil(size/16)).
- Read the stream as packets; each starts with two little-endian u16 words w0, w1.
- `(w0 & w1) == 0xFFFF`: padding; skip to the next 512-byte boundary of the
  USB transfer.
- Otherwise tile x = w1 & 0x7F, tile y = (w1 >> 7) & 0x7F.
  Out-of-range tile = bogus: skip 4 bytes (counted).
- `w1 & 0x4000` set: solid tile, colour = w0 (RGB565), packet is 4 bytes.
- Else 256 little-endian RGB565 pixels follow (row by row), packet 0x204 bytes.
- RGB565 -> RGB: r = (p>>8)&0xF8, g = (p>>3)&0xFC, b = (p<<3)&0xFF.
- A packet cut by the end of a transfer is kept and finished with the next one.
- Changed tiles are marked so only they are redrawn.

## Screen and controls
- Default window 1000x700; overlay text colour (40,190,40) with (20,20,20)
  border; toolbar orange (255,137,0) on (242,242,230), hover (204,255,153);
  canvas background #808080. (`dover` module consts, `vidcanvas`)
- Video settings ranges: phase 0-31, noise 0-10, flatness 0-15
  (slider defaults in the dialog: phase 0, noise 3, flatness 2). (`dialogs.Video`)
- Ctrl-Alt-Del = press Ctrl_L, Alt_L, Delete then release in reverse. (`actions.CMD_salute`)
- One-shot special keys press, wait 0.05 s, release. (`actions.keySimulate`)
- Release a captured mouse: left Alt+Ctrl+Shift together, or circle gesture.
  (`vidcanvas` text). The app uses left Ctrl+Alt+Shift.

## How the app is put together
- One Mac app window (`src/console.rs`), USB through the nusb library (`src/usbdev.rs`):
  640 KB video reads like the original (4 queued, a failed read is retried), replies read one packet
  at a time, commands one transfer each. It scans for the dongle once a second and
  waits 0.8 s after it appears before opening it (hubs need the moment).
- Mac Cmd is sent as the GUI (Windows) key; left Ctrl+Alt+Shift lets go of the
  keyboard and mouse.
- Light or dark follows the system unless Settings → Appearance picks one; the
  choice and the support-file folder are kept in
  `~/Library/Application Support/Crash Cart Console/settings.txt` (`src/files.rs`).
- Mouse tracking (the app's own tuning): moves are sent as they happen, capped at
  60/125/250 per second (default 125), clamped to the picture's edge while dragging;
  relative mode uses raw movement, a 0.25-3x speed setting with fractions carried
  over, and "Re-sync pointer" (40 moves of -100,-100); trackpad scrolling sends one
  120-step notch per ~100 px.
- "Keep pressing a key" taps one key (press, 0.05 s, release) every 0.25/0.5/1/2 s
  until stopped, e.g. F12 while a server boots. Default F12 (HID 0x45), 0.5 s.
- The support files (`usbip.fgz`, `cc.fc5`) are found on the computer or chosen in
  Settings; they are not shipped.
- A firmware update asks first.
- No automatic picture fine-tune after "Auto-adjust" (`fineTuneXYStep`); position
  is set by hand (estimated gap).

## Version 2 changes (video and layout)
- Only changed tiles go to the screen: the decoder keeps, per row of tiles, the leftmost and
  rightmost changed tile; neighbouring changed rows are merged into one rectangle and copied
  into the screen texture with a partial update. A whole upload happens only when the picture
  size changes.
- The USB threads wake the window when video or a reply arrives; otherwise it redraws ten times
  a second (or every 8 ms while key presses or mouse moves are queued).
- A damaged stream asks for a whole frame (`i`) at most twice a second.
- Picture fills the window; a floating toolbar appears at the top edge, while there's no picture
  or while a menu is open. Whole-number sizes (100%, 200%) are drawn with sharp pixels.
- "Type text" types pasted text on the server (US layout, Shift added as needed, 15 ms per
  key step). "Boot key" keeps tapping F1/F2/F8/F10/F11/F12/Del/Esc/Enter/Space.

## Version 2 Mac look (Apple Human Interface Guidelines)
- Mac menu bar (`src/macmenu.rs`, muda): App (About, Settings… ⌘,, Hide, Quit), File (Save
  Snapshot), Edit (Type Text on Server…), View (Fit to Window, Actual Size, Show Keyboard, Enter
  Full Screen ⌃⌘F), Server (Ctrl-Alt-Delete, Windows key, lock keys, Boot Key, Auto-Adjust,
  Reconnect Keyboard and Mouse, Connect/Disconnect), Window. Other Command shortcuts are left
  alone because Command goes to the server as its Windows key.
- System font (SF Pro, read from macOS at start), 13 pt text, system colours and blue accent,
  light/dark following the Mac. Controls over the picture use a dark HUD material.
- Toolbar: floating HUD with icon buttons and help tags. Settings: its own window with General,
  Picture and Advanced tabs. Keyboard viewer: HUD panel with a close button at its top left.
  Firmware question: a Mac-style alert.

## Misread video modes
- If the server switches mode while the dongle is measuring it (e.g. Linux taking over the
  screen during boot), the dongle can latch an in-between mode such as 1600x1208 at 63 Hz
  and keep reporting it with noVideo 0. The picture is then squeezed and shifted with an
  edge cut off, until the dongle is unplugged and plugged back in.
- The app checks each reported mode against common VESA/CEA sizes and refresh rates
  (`proto::mode_is_plausible`). When a mode looks misread for 2 s, it sends `r` (video
  engine reset, then `g`, `i`, `s`), up to twice 4 s apart; if the mode is still misread it
  loads the FPGA again (what a replug does). It stops at the first step that gives a normal
  mode and gives up on that mode after the reload, with a message.

## Openterface KVM-Go (a second kind of adapter)
Not the dongle's protocol at all: the KVM-Go is two standard USB devices.

| Part | USB id | What the computer sees | How the app uses it |
|---|---|---|---|
| Video (MS2130S, or MS2109S on some models) | 345F:2132 or 345F:2109 | A camera (USB video class) | AVFoundation (Mac) / Media Foundation (Windows), 32-bit BGRA frames |
| Keyboard and mouse (CH32V208) | 1A86:FE0C | A serial port | CH9329 serial protocol, 115200 baud (9600 tried if it doesn't answer) |

The older Mini-KVM has video 534D:2109 (MS2109) or 345F:2130 (MS2130) and a CH9329 behind a
CH340 serial chip (1A86:7523). A lone CH340 is ignored: it's a common chip.

CH9329 frames: `57 AB 00 cmd len data… sum`, sum = low byte of the total of every byte before
it. Replies use cmd | 0x80 (cmd | 0xC0 for an error).
- `01` get info, no data. Reply `81`: chip version, server USB connected (1), lights (bit 0 Num,
  1 Caps, 2 Scroll: the same bits as the dongle's), 5 reserved.
- `02` keyboard, 8 bytes: modifier bits (bit n = HID 0xE0+n), 0, up to six HID key codes.
- `04` absolute mouse, 7 bytes: `02`, buttons, x (u16 LE, 0-4095), y (u16 LE, 0-4095), wheel.
- `05` relative mouse, 5 bytes: `01`, buttons, dx (i8), dy (i8), wheel.
- `17` USB drive (KVM-Go's CH32V208 only), 5 bytes: four zeros, then 0 (to this computer),
  1 (to the server) or 3 (ask). Reply `97`: the side it's on (0 or 1). The app asks every 2 s
  while connected, so a switch made elsewhere shows up too.
- Wheel: notches as i8, positive = up (the app's 120-per-notch, up-negative value is turned
  around).

How it fits the app (`src/openterface.rs`, `src/capture/`): the console still speaks the
dongle's messages. The Openterface link turns `k` and `m` into CH9329 reports (it keeps the
held keys, since each report is the whole keyboard), answers `s` with a dongle-style `S`
status (FPGA "loaded", no_video 0 while frames arrive, size and rate of the capture format,
lights and "keyboard okay" from the info reply, misc settings echoed back so relative mouse
mode works), answers `v` with its own details, and ignores the dongle-only commands (FPGA,
firmware, phase, DDC, video reset). Frames go into the same picture buffer as the dongle's
tiles, a row at a time, and only the 16 x 16 tiles that changed are marked for the screen.

