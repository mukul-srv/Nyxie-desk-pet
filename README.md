# Nyxie: Mukul's desktop cat

> Nyxie was inspired by Arpit Walia's desk pet, [Arpit-oo/bell-deskpet](https://github.com/Arpit-oo/bell-deskpet), and began from that code, with permission. The commit history keeps Arpit's original work under Arpit's name. Nyxie is developed separately and is not a GitHub fork.

Nyxie is a Windows-first animated desktop pet and local task helper, built from the supplied black-and-neon-lime cat drawings. Sitting, she is a layered puppet: tail, ears, front paws, eyes and breathing move on their own, her eyes lean toward the pointer, her mouth moves with replies and she grins at happy ones, and activity props move with the skate and tea poses; her body breathes, bobs, and tilts with her mood. Voice is the primary conversation path: say **“Nyxie”**, **“Nyx”**, or **“Nixie”**, pause for the meow and three listening dots, then ask in English, Hindi, or Hinglish. Replies are English by default, even after spoken Hindi. If you explicitly ask for a Hindi reply, Nyxie uses English-led Hinglish in Latin letters; she never writes Devanagari or answers in full Hindi. Calling her again while she speaks cuts off her audio and returns her to listening. Replies appear in a typewriter bubble that grows to fit multiple lines and stays open while local speech plays. Meows, purrs, and hisses are separate expression sounds. Drag Nyxie along any monitor edge; corners magnetically snap into place and the body is pixel-aligned against both adjoining edges. The context menu can start or stop her slow perimeter roam.


The project keeps the existing task planner and optional ESP32 desk display. The Rust app also serves its own planner at `http://localhost:7777`.

```
companion/   Rust desktop pet, local assistant and planner (nyxie.exe)
firmware/    Optional ESP32 desk-display firmware (PlatformIO)
tools/       helper scripts
```

## Run locally

The Windows build uses Rust's MSVC target, Microsoft C++ Build Tools and the Windows SDK. They are installed on this PC; open a new PowerShell window after installing Build Tools so Rustup is available on `PATH`.

```powershell
cd companion
ollama pull qwen2.5:1.5b
cargo build --release
target\release\nyxie.exe
```

Run `tools\install-voice-models.ps1` from the repository root to install the local wake, English and multilingual speech recognition, speech detection, and Kitten voice models. Choose Hindi or automatic English/Hindi recognition under **Settings → Voice conversation** when speaking Hindi or Hinglish.

The optional ESP32 desk display is disabled by default, so Nyxie will not connect to the original author's robot or scan the LAN. Use `--host <your-device-ip>` if you have your own display. `--install` enables Nyxie at login; `--no-overlay` runs the planner and helper without the animated desktop pet. Microphone listening is on by default; turn it off in Nyxie's Settings whenever you want.

Right-click the pet for its controls, double-click to open the planner, and click the speech bar to dismiss it. The bar reveals text character-by-character; the cat's paws and mouth react while it types.

## Local assistant

Ollama is bound to `127.0.0.1:11434`; the active listener was verified on loopback. The machine environment has a wildcard default, but the user-scoped Ollama setting overrides it with `127.0.0.1:11434`. llmfit 1.1.22 is installed per-user at `%LOCALAPPDATA%\Programs\llmfit-1.1.22\llmfit.exe`; its release checksum was verified and Windows reports a valid Authenticode signature. It detects a Ryzen 7 7735HS and an RTX 4050 Laptop GPU with 6 GiB VRAM. Nyxie now uses `qwen2.5:1.5b` only when a request needs the LLM; explicit common voice commands are routed locally. Ollama unloads the model 5 seconds after a response. The app uses a 3,072-token context, two CPU threads and short replies.

Nyxie runs common Windows actions and planner commands directly. She uses local Ollama for open-ended requests and interpretation. “Find file named README.md” searches names, and “find me the document about project planning” searches readable contents. File search prioritizes personal and coding folders before its bounded fixed-drive scan. “Open Notepad and type …” saves the text to a new local note and verifies that its Notepad document came to the front. “Tell Claude …” can fill a focused, blank Claude desktop composer for review. Coding approvals require confirmation and an unchanged approval button. She can also click a named button or press a key in the app you used last, answer weather, news and score questions, and draft WhatsApp messages. Anything that could send, delete, buy or approve waits for your confirmation. For what to say, see [Running Nyxie](RUNNING.md).

### Notifications

Nyxie uses Windows' `UserNotificationListener` API to read app toast notifications from Action Center. It polls every 500 ms, saves each new item's source, title and body to the local inbox, then removes its Action Center entry only after the save succeeds. When voice is ready, a fresh toast opens a voice window for up to 60 seconds. A quiet or unrelated utterance does not consume the notification context, so you can still say “read it,” “open it,” “open them,” or “no” on a follow-up turn. “Open it” can still refer to the newest recent notification for two minutes. Use “no” to leave it saved without opening. You can later wake her and ask “what was my last notification?” Reading or opening marks it read but does not erase it; delete an inbox entry only when you explicitly choose Dismiss. Windows may show an app's banner before Nyxie captures the toast. **Settings → Windows notifications → Hide Windows pop-ups for apps Nyxie relays** turns that banner off per app after its first relayed message and restores the old setting when switched off or uninstalled. Windows Do Not Disturb also hides banners. Windows alerts that are not app toasts (such as some security and device notices) are outside this listener and may still appear directly. The permission prompt is opened from Nyxie's Settings and must be accepted by the user.

### Personal model

Nyxie uses `qwen2.5:1.5b` by default. Once you complete the guarded Unsloth workflow in `training/nyxie/README.md` and register `nyxie-qwen2.5:1.5b` in Ollama, she automatically prefers that personalized model; otherwise she falls back to the base tag. Restart Nyxie after registering it. English remains the default, and the app independently blocks Devanagari output.

To build and register the per-user sparse MSIX identity needed for the listener:

```powershell
# From the repository root. Build Tools are already installed on this PC.
# On another PC, install Build Tools first with tools\install-windows-build-tools.ps1.
rustup default stable-x86_64-pc-windows-msvc
.\tools\build-notification-package.ps1 -Install -TrustDevelopmentCertificate
```

The `-TrustDevelopmentCertificate` switch imports the public signing certificate into the current user **Root** store so Windows accepts this local development MSIX. This is a user-scoped Root-store trust change; it does not modify Local Computer stores. `tools\remove-notification-signing-certificate.ps1` removes the user certificate and any matching Local Computer **Trusted People** entry (the latter may prompt for UAC). The package script builds, signs and registers the sparse package identity. Launch **Nyxie** from the Windows Start menu, open Settings, choose **Enable notification relay**, and accept the Windows permission prompt. For development, `companion\target\release\nyxie.exe --test-toast` creates a test toast. Nyxie should show a source-only bubble, save its text in **Nyxie's inbox**, and remove its Action Center entry. Open the inbox to reveal the saved text. Then repeat with a toast from another app to verify the cross-app path. The local Ollama helper reads a notification only when asked; notification text is treated as untrusted input. Notification contents stay on this PC. Remove the package identity with `tools\uninstall-notification-package.ps1`.

Windows requires both a package identity with the `userNotificationListener` capability and separate user permission. See [Microsoft's listener guide](https://learn.microsoft.com/en-us/windows/apps/develop/notifications/app-notifications/notification-listener) and [capability reference](https://learn.microsoft.com/en-us/windows/apps/package-and-deploy/app-capability-declarations).

### Fine-tuning

The Ollama model is not fine-tuned yet. A synthetic seed set of 32 training and 8 held-out examples is staged in `training/nyxie/`; the examples are synthetic and based on preferences Mukul confirmed in this conversation, with no notification text or private messages. On 2026-12-07, free system RAM measured 2.31 GiB, below the training script's 7 GiB safety gate, so training was not started. [Unsloth's current requirements](https://unsloth.ai/docs/get-started/fine-tuning-for-beginners/unsloth-requirements) list 3.5 GB VRAM as the minimum for 3B QLoRA; Nyxie's script also requires an explicit quiet session so training cannot compete with Claude, Codex or Nyxie. [Colibri](https://github.com/uv-genai/colibri) streams experts for sparse MoE models; it cannot prune or fine-tune this dense Qwen model. Its documented GLM-5.2 setup needs roughly 25 GB RAM and 370 GB of model storage, so it does not fit Nyxie's low-memory, fast-response goal.

Nyxie's settings and planner data live under `%APPDATA%\nyxie\`; her log is `%TEMP%\nyxie.log`.

### Claude Code hooks

In `~/.claude/settings.json`, point `UserPromptSubmit`/`PostToolUse` at `nyxie.exe --claude working`, `Notification` at `--claude waiting` and `Stop` at `--claude done`. These hooks only report Claude's state to Nyxie. To draft text in the Claude desktop app, focus its blank composer and say “tell Claude …”.

## Checks

Pull requests run only what their files touch: `cargo test` for the app, a firmware build, and a PowerShell syntax check. Documentation-only changes run nothing, and no check is required to merge.

## Robot

### Hardware

ESP32-D0WD + 2.8" ILI9341 SPI TFT (no touch).

Wiring: VCC+LED → 3V3, GND, CS → 5, RST → 33, DC → 27, MOSI → 23, SCK → 18, MISO → 19.
Display: `ILI9341_2_DRIVER`, SPI 20 MHz, BGR, `invertDisplay(true)`, landscape.

### Flash

```
cd firmware
pio run -e deskpet_ota -t upload    # over WiFi
pio run -e deskpet -t upload        # USB: hold BOOT, tap EN; 57600 baud
```

The OTA host is set in `platformio.ini`. The OTA password is `PET_OTA_PASSWORD` in `src/config.h`; change it.

### First run

With no saved WiFi, the robot opens a `DeskPet-Setup` access point. Join it and enter your WiFi at 192.168.4.1. If your network isolates clients (common on campus networks), use a Windows Mobile Hotspot instead.

On boot the info panel shows once. After that the face takes the whole screen, and the panel slides back in only when there's something to show: a hype line, Claude waiting, a pomodoro, lyrics, or a new app or task.

### HTTP API (port 80, JSON with `Content-Type: application/json`)

- `GET /` phone control page (themes, colours, moods, pomodoro)
- `GET /api/status`, `GET|POST /api/settings`
- `POST /api/state` companion update (activity, music, lyrics, task, mood, say)
- `POST /api/say` `{"text":"LET'S GO","mood":"excited","ms":6000}`
- `POST /api/mood` `{"mood":"love","ms":5000}`: idle happy excited focus music sleepy sus sad angry surprised love
- `POST /api/anim` `{"name":"lookaround|curious|wiggle|yawn|peek"}`
- `POST /api/claude` `{"state":"working|waiting|done|none","project":"nyxie"}`
- `POST /api/pomodoro` `{"action":"start|stop|skip"}`
- `POST /api/art` base64 56x56 RGB565 album art

## Credits

Based on [bell-deskpet](https://github.com/Arpit-oo/bell-deskpet) by Arpit Walia.
