# Product

<!-- impeccable:product-schema 1 -->

## Platform

Windows desktop app with an embedded WebView planner and optional ESP32 desk display

## Users

One primary user: the owner of this Windows laptop, using a desktop companion while working across local files, apps, browser tabs, and task lists.

## Product Purpose

Nyxie is a voice-first personal desktop pet and local task helper. She organizes work and acts on direct laptop requests. Wake-word detection, speech recognition, text-to-speech and chat are designed to stay on this laptop. The packaged Windows notification relay is implemented; Windows may show a toast briefly before Nyxie captures it.

## Positioning

Nyxie combines a user-owned cat mascot, an Ollama model running on the laptop, task planning, and guarded desktop actions in one personal companion.

## Operating Context

The planner and optional text chat are web surfaces rendered in an embedded WebView inside a Windows-first Rust desktop app. The native shell draws Nyxie's transparent animated overlay and can connect to an optional ESP32 desk display. The local app stores tasks and preferences under the user's app data directory. Ollama runs the chat model on localhost; Sherpa-ONNX runs voice locally.

## Capabilities and Constraints

- Preserve task, reminder, habit, notes, planning, focus, and timer features where they support the user's workflow.
- Use the user's supplied neon-lime and black cat artwork as Nyxie's mascot reference.
- Voice is Nyxie's primary conversation path, with optional text chat as a fallback. Wake names: “Nyxie”, “Nyx”, or “Nixie”. Calling during TTS interrupts playback and returns to listening. The local streaming recognizer supports English and Hindi with automatic language selection. Replies are English by default; explicitly requested Hinglish uses Latin letters, never Devanagari. Speech models run locally; audio is not saved. Meows, purrs, and hisses remain separate expression sounds.
- The typewriter bubble grows for longer responses and stays visible while the local voice is playing.
- The pet can be dragged anywhere along the monitor perimeter or set to roam the edges at a calm pace; square corner turns let her clip flush against both adjoining edges.
- Route common apps, planner commands, Notepad typing, and explicit filename/document searches locally before using Ollama. Use the local model for open-ended task help or interpretation. Direct user requests may perform non-destructive actions. Destructive actions require confirmation. A clear “tell Claude” request can fill a verified blank desktop composer for review. Approving an external prompt always requires a separate confirmation.
- Nyxie may search local filenames and readable text contents when asked, then open a requested file. File access stays local and bounded to fixed drives; system/app/cache folders, network drives, and removable media are skipped. PDF/Office text extraction is not implemented.
- “Open Notepad and type …” creates a local note with the supplied text and foregrounds the matching Notepad document. A plain “type …” follow-up immediately after opening Notepad uses the same path. Other typing requires an explicit destination.
- Windows app-toast notifications should be saved locally before Nyxie removes the Action Center entry. When the microphone is ready, fresh items arm a 60-second voice reply window (“read it”, “open it”, or “no”); “open it” can still refer to the newest notification for two minutes, and later voice requests can read the local history. Reading or acting on a notification must keep its saved history until Mukul explicitly deletes the inbox entry. Notification access requires Windows capability and explicit user permission; system/security notices outside Windows' app-toast listener may still appear directly.
- App/window launching, browser actions, file search scope, notification retention, and the optional hardware display are implementation details that should remain configurable where practical.
- Windows app-toast capture is implemented in the packaged app and permission is allowed on this laptop. Do Not Disturb is enabled for this Windows account with priority exceptions cleared, routing standard app toasts through Action Center for Nyxie to save and remove. System/security notices outside the toast listener are not redirected.
- The selected Ollama model is a compact dense Qwen model. No fine-tuning has been performed; Unsloth/QLoRA needs user examples and a separate training run. Colibri streams experts from sparse MoE models and does not apply to the current dense Qwen model.
- The full acceptance checklist, verification record, and remaining limits are in [PROJECT_SCOPE.md](PROJECT_SCOPE.md).

## Brand Commitments

- The mascot is named **Nyxie**.
- Mukul also calls her **Nyx**.
- In assistant replies, introduce her identity as “Nyx (short for Nyxie)” when useful.
- The supplied character sheets show a black, expressive cat on neon-lime ground. Preserve that recognizable character.
- The planner shares Nyxie's near-black and neon-lime palette. Keep colors centralized so a theme picker can be added later.
- Text has a playful anime-neko voice with occasional “nyah” phrasing and text emoticons.
- The pet's spoken voice stays local, character-consistent, and responsive to mood and activity.

## Evidence on Hand

- Existing task planner and Ollama integration in `companion/src/`.
- Mascot references: `companion/assets/nyxie/reference/Neon Lime Cat Doodle Sticker Sheet.png` and `companion/assets/nyxie/reference/Neon Cat Chaos Character Sheet.png`.
- Windows notification listener and microphone access require the packaged app identity, declared capabilities and user-granted permissions.

## Product Principles

- Keep task and assistant data on the laptop.
- Let the user ask naturally, with visible confirmation for destructive or approval actions.
- Keep spoken replies brief and let the animated pet remain expressive while she talks.
- Treat notifications as user content and keep them retrievable after the original toast is dismissed.
