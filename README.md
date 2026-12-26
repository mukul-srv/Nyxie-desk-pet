# Nyxie

![A black cat with blinking lime eyes peeks over the desktop edge beside a listening bubble.](docs/readme/nyxie.svg)

Nyxie lives on the edge of your Windows desktop. Double-click her to open the task planner, or say **“Nyxie”**, wait for the meow and ask her to find a file. Say her name again to interrupt a spoken reply.

## First run

Install Rust with the MSVC toolchain, Microsoft C++ Build Tools, the Windows SDK and Ollama. From the repository root in PowerShell:

```powershell
.\tools\install-voice-models.ps1
ollama pull qwen2.5:1.5b
cd companion
cargo build --release
.\target\release\nyxie.exe
```

**The microphone is on by default.** Right-click Nyxie to change voice settings or start a perimeter walk. Drag her to another edge to park her there. The [local planner](http://localhost:7777) also works without the overlay (`--no-overlay`).

## What happens after the meow?

```mermaid
flowchart TD
  V([Local speech recognition]) --> R{Request}
  R --> D["Command:<br/>desktop or planner"]
  R --> L["Open question:<br/>local Ollama"]
  D & L --> S([Bubble and voice])
  classDef pet fill:#c2ff52,color:#10140f,stroke:#699321
  classDef app fill:#171c22,color:#fff,stroke:#77818b
  class V,S pet
  class R,D,L app
```

Sending, deleting, buying and approving require confirmation. See [voice examples](RUNNING.md) or the [setup and API reference](REFERENCE.md) for notifications, model settings and the optional ESP32 display.

Nyxie began with Arpit Walia’s [bell-deskpet](https://github.com/Arpit-oo/bell-deskpet), used with permission. Development continues separately, with the original commits preserved.
