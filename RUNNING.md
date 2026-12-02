# Running Bell

Bell = ESP32 robot (`firmware/`) + Windows companion app (`companion/`, `bell.exe`).
The companion watches what you do on the PC and pushes mood/state (relax, happy,
focus, music, Claude status...) to the robot over WiFi. **No WiFi link = robot
shows the default face only.**

## 1. Turn on the hotspot (every boot)

The robot joins the Windows Mobile Hotspot (SSID `<hotspot-name>`, subnet `192.168.137.x`).

```powershell
powershell -ExecutionPolicy Bypass -File C:\code\bell\tools\hotspot.ps1
```

Or: Settings → Network → Mobile hotspot → On. Then power the robot; give it ~10 s to join.

Check it joined:

```powershell
arp -a | findstr 192.168.137
```

You should see one `192.168.137.x` entry (ESP32 MAC `70-4b-ca-...`).

## 2. Start the companion

```powershell
Start-Process C:\code\bell\companion\target\release\bell.exe
```

Options: `--host <ip>` (default `<display-ip>`, env `DESKPET_HOST`), `--name Arpit`, `--no-overlay`.

If the robot isn't at the default IP, the companion finds it on its own: it scans
the ARP table for `192.168.137.x` neighbours every 15 s while offline.

- Desktop pet notch shows up at the top of the screen.
- **Double-click the notch** (or right-click → Open Bell app) → native Bell window
  (`bell.exe --app`, frameless WebView2, same black/white look). Browser fallback: http://localhost:7777
- **Click the notch** → robot screen cycles: Face → Spotify → Clock → Focus → Life in weeks. Manual pick sticks 2 min, then auto.
- **Right-click the notch** → Timer (1m…1h, +1m, stop), Pomodoro (start/skip/stop), Robot screen (pick any, Full screen toggle).
- App Pet page: same screens, timer card, Full screen switch (hides the robot's bottom strip; saved on the robot).
- Life in weeks uses birthday `BIRTH_Y/M/D` in `firmware/src/config.h`.

Robot screen API: `POST /api/view {"view":"next"|"face"|"music"|"clock"|"focus"|"life"|"auto"}`, `POST /api/timer {"action":"start"|"add"|"stop","seconds":N}`, `POST /api/settings {"fullscreen":true}`.

## 3. Check it's connected

```powershell
Get-Content "$env:TEMP\deskpet-companion.log" -Tail 5
```

Good: `pet connected at http://192.168.137.x`.
Bad: `pet unreachable ...` → hotspot is off or the robot isn't powered/joined (go back to step 1).

## Build

```powershell
cd C:\code\bell\companion
taskkill /F /IM bell.exe      # running exe locks the file
cargo build --release
```

## Firmware

```powershell
cd C:\code\bell\firmware
pio run -e deskpet -t upload          # USB, COM10 @ 57600
pio run -e deskpet_ota -t upload      # OTA over the hotspot (password deskpet)
```

OTA targets `<display-ip>` by default. If the robot got another IP, run with
`--upload-port 192.168.137.x`.

First boot / new WiFi: the robot opens the WiFiManager portal AP. Join it from
your phone and enter the hotspot SSID and password.

## Claude Code hooks

See README: hooks call `bell.exe --claude working|waiting|done`.

## Troubleshooting

| Symptom | Cause | Fix |
|---|---|---|
| Face shows, never changes mood | Robot offline | Hotspot on (step 1), check the log |
| `pet unreachable` forever | Robot not on the hotspot | `arp -a`, power-cycle the robot |
| `cargo build` "Access is denied" | bell.exe still running | `taskkill /F /IM bell.exe` |
| OTA fails | IP changed | Pass `--upload-port` with the IP from `arp -a` |

## Local AI (Ask Bell)

Runs on the laptop via [Ollama](https://ollama.com) with `qwen2.5:3b` (`ollama pull qwen2.5:3b`). Nothing leaves the machine.

- **Ask Bell** page / **Ctrl+K** anywhere in the app: chat; Bell can add tasks, complete tasks, set reminders,
  run timer / stopwatch / pomodoro, play-pause-skip music, open a Spotify search, switch the robot screen,
  make faces, start focus mode.
- **Tasks → Dump a list**: paste any text → tasks with time, due date, priority.
- **Notepad inbox**: Tasks → Open Notepad inbox (`%APPDATA%\deskpet\inbox.txt`). Type, Ctrl+S → imported, file cleared.
- **Today → Plan my day**: AI schedule for the rest of the day.
- **Notes** page: quick notes, pin, turn into task.

First question after boot loads the model (Bell warms it up in the background at start). Without Ollama the
paste box still works: one task per line, quick-add syntax.

## Voice (talk to Bell)

All local, in `%APPDATA%\deskpet\ai\`:

| Part | What | Get it |
|---|---|---|
| Speech-to-text | whisper.cpp GPU build `whisper-bin-win-cuda-12.4.0-x64.zip` → `ai\whisper-cuda\` (CPU `whisper-bin-x64.zip` → `ai\whisper\` as fallback) + `ggml-small.en.bin` in `ai\whisper\` | Bell keeps `whisper-server` running on 127.0.0.1:8178 |
| Voice | Piper `piper_windows_amd64.zip` + `en_US-lessac-medium.onnx` (+ `.json`) | unzip to `ai\piper\`, voice in `ai\voices\` |
| Brain | Ollama `qwen2.5:7b` (falls back to `qwen2.5:3b`) | `ollama pull qwen2.5:7b` |

- Ask Bell page: mic button or **Ctrl+Space** → talk → auto-stops when you go quiet → Bell answers out loud.
- Right-click desktop pet → **Talk to Bell** opens the app already listening.
- Settings "voice" switch = Bell also speaks its pet lines (Piper voice; no robotic Windows fallback).
- Swap voice: drop another Piper `.onnx` in `ai\voices\` and change `VOICE` in `companion/src/voice.rs`.

### Bell's voice (Kokoro) + "Hey Bell"

- Voice: [Kokoro](https://github.com/thewh1teagle/kokoro-onnx), local. Python 3.11 venv at `ai\tts-venv`
  (`pip install kokoro-onnx soundfile`), model `kokoro-v1.0.fp16.onnx` + `voices-v1.0.bin` in `ai\kokoro\`.
  Bell runs `companion/tts/tts_server.py` on 127.0.0.1:8179. Falls back to Piper if missing.
- Pick a voice: right-click the pet → Voice (Onyx, Fenrir, Michael, Adam, George/Jarvis, Lewis, Daniel, Heart) and
  "Toggle commanding effect" (deeper pitch + small hall). Default: Onyx, commanding.
- Wake word: always-on mic (local VAD + whisper). "Hey Bell, <command>" or "Hey Bell" … then the command.
  "Quiet" / "shut up" / "stop talking" / "don't speak" → cuts Bell off and mutes; "Hey Bell, you can talk" → unmutes.
  Toggle in the pet menu ("Listen for 'Hey Bell'", "Mute Bell's voice"). Debug: set `BELL_WAKE_DEBUG=1`.

### Trained voices (RVC) + Prime persona

- `voice-rvc/` (repo root): Kokoro → your trained RVC v2 model → body shift + sound design. Python 3.10 venv in
  `voice-rvc\.venv`. Full guide: [voice-rvc/README.md](voice-rvc/README.md).
- One folder per voice in `voice-rvc\voices\<name>\` (`.pth`, `.index`, `voice.json`). New voice →
  `python tune.py <name>` → shows up in right-click → Voice as "<label> - trained voice".
- Picking one makes Bell start `voice-rvc\server.py` on 127.0.0.1:8180 (log `voice-rvc\server.log`, ~30 s
  warm-up). Bell speaks with Kokoro until it's up, or if it dies.
- Personality **Prime** (app → Personality): noble robot-mentor lines and AI chat style. Current setup:
  personality `prime`, voice `rvc:prime`.
