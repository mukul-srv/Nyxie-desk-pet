# Running Nyxie

Nyxie is the installed Windows desktop pet and voice-first local task helper. The detailed setup, assistant actions, notification relay, model constraints, and the full acceptance checklist are in [README.md](README.md), [PROJECT_SCOPE.md](PROJECT_SCOPE.md), and [vault/Ops/Run Nyxie.md](vault/Ops/Run%20Nyxie.md).

## Start a conversation

1. Launch **Nyxie** from the Windows Start menu.
2. Say **“Nyxie,” “Nyx,” or “Nixie”** and pause for the trill or listening dots. Try **“How are you?”**, **“Open File Explorer”**, or **“What time is it?”**
3. Start Ollama from the Windows Start menu when you want open-ended local chat. Direct app commands, routines, notification commands, and explicit internet lookups work with Ollama closed.

Tap Nyxie to pet her. She cycles through a head scritch, a peek, a yarn hunt, a paw wash, and a box ambush. When she is idle, hover briefly for a quiet slow blink. Right-click **Play with Nyxie** or open the **Pet** page to request a catnap, butterfly watch, or costume trick. You can also say **“Nyxie, take a nap”**, **“watch a butterfly”**, or **“show off your costume.”** Call her or drag her to interrupt an activity. **Settings → Nyxie → Play on her own** controls quiet idle activities. Windows reduced-motion settings stop automatic scenes and use still poses or effects for requested play. **Cat sounds** and **Spoken replies** can be set separately.

English recognition uses the compact Moonshine model by default. In **Settings → Voice conversation → Speech recognition language**, choose **Hindi** or **English and Hindi (automatic)** for Hindi or Hinglish input. These use the multilingual Nemotron model. Recognition runs locally on one CPU thread and loads only the selected model. Replies are English by default. Ask for Hinglish for an English-led reply in Latin letters.

The bubble shows listening dots and updates the transcript as speech is recognized. After about 2.5 seconds of quiet, Nyxie sends the command and clears the dots. After replying, she accepts a follow-up briefly and shows the dots again when she hears speech. Say **“Nyxie”**, **“Nyx”**, or **“Nixie”** during speech to interrupt her. **Cat sounds** and **Spoken replies** can be set separately.

To reposition her, drag along an edge and ease the pointer toward a corner; Nyxie snaps flush to both edges. Right-click **Roam around the monitor** to start or pause her slow perimeter walk.

**Tuck away between messages** holds the pet at her current dock. Hover over the visible edge strip to reveal her. She stays out while the pointer is over the dock. **Eyes follow mouse** moves her pupils during her rigged poses. Turn it off to keep her neutral gaze.

Right-click **Notch style** or open the **Pet** page to choose **Classic**, **Capsule**, **Pixel Arcade**, or **Chisel**. The frame shapes its exposed corners as she moves between monitor edges. Pixel Arcade uses stepped corners and pixelated sprites. Chisel uses angled cuts.

Open **Costumes** to dress Nyxie as one of nine Marvel characters or choose **Classic Nyxie** for her regular look. Her headpiece follows her other poses as she walks, sleeps, or plays. **Speech bubble** has separate controls for width, text size, and typeface. Those choices and a pinned position are saved locally.

Nyxie loads transcription after a wake word or new notification. The first command after idle may take a moment while the model loads. You can speak while it loads. To keep the microphone and use bubbles plus cat sounds, turn off **Spoken replies** in Settings.

## WhatsApp

In **Settings → WhatsApp contacts**, save the name you say aloud and the contact's international number, including the leading plus sign. Say **“Nyxie, open WhatsApp and text Arpit hi”** using the name you saved. Nyxie opens the desktop client with the requested draft. Review the recipient and text there, then press Send.

## Routines and internet

- **“Open File Explorer then open Calculator”** runs both steps in order. Nyxie reports completed steps and stops at the first failure.
- **“Teach routine coding: open File Explorer then open Calculator then focus for 25 minutes.”** Review the proposed steps and say **“Save routine.”** Say **“Run routine coding”** later. Settings lists saved routines and provides Run and Forget controls. Steps can open a Start Menu app, an absolute file path, an HTTP(S) page, create a Notepad note, or start a focus timer. Use quotes around an argument containing “then.”
- **“Look up lunar eclipses online”** fetches a Wikipedia result. Say **“Open source”** to open the article. **“Search the web for lunar eclipses”** opens a general browser search. These send the explicit search topic to the respective provider.
- **“What did I miss?”** groups unread notification counts by app. Turn on **Settings → Windows notifications → Save alerts quietly while coding** to collect toasts without a bubble or follow-up prompt while Nyxie detects coding activity.

## Local helper

Opening an app uses its Start Menu name, including registered Windows apps without a shortcut file. Say **“Nyxie, open Calculator”** or **“Snipping Tool kholo”**. If Nyxie gets the app name wrong, follow up with **“I meant Calculator”**. She opens the corrected app and saves the earlier name locally after verifying the launch. You can review and remove these mappings in **Settings → Learned app names**. They apply only to plain app launch requests. The last recognized phrase is shown in **Settings → Voice conversation**.

Ask Nyxie to manage tasks and reminders, find local files, open a file or app, open browser tabs, or scroll. **“Open Notepad and type hello world”** saves the exact text to a fresh note in `%LOCALAPPDATA%\nyxie\notes` and brings its document to the front. **“Open Notepad”** followed immediately by **“type hello world”** does the same. If a request to open another app and type leaves the destination unclear, Nyxie asks you to name the app again.

For Claude, focus the desktop app's blank composer and say **“tell Claude”** followed by your text. Nyxie can place it in a composer Windows exposes and can verify. Review the draft before sending. To approve a supported coding prompt, have the prompt visible, ask Nyxie to approve it, and use Confirm in her chat. Nyxie rechecks the same approval control before activating it.

Simple actions go straight to Windows or the planner. Nyxie calls Ollama for requests that need it and uses a short idle window so the model releases memory between conversations.

**Settings → Saved replies and tool phrases** lets Nyxie reuse Ollama answers to standalone knowledge questions, even after a restart. A repeat such as **“What is photosynthesis?”** can be answered without Ollama. Small talk like **“How are you?”** is handled directly.

When Ollama correctly maps a request to a file-name search, a file-content search, or an app launch, Nyxie can save the phrasing with a slot for the target. For example, after **“In my local files, search document contents for sprint planning”** succeeds, **“In my local files, search document contents for design review”** can run a fresh search without Ollama. Nyxie stores up to 64 tool phrases and up to 160 standalone answers for seven days per answer. Use **Clear saved replies and phrases** to erase the cache in `%APPDATA%\nyxie\reply-cache.json`.

Nyxie's notification relay captures Windows app toasts with the user-approved `UserNotificationListener` permission. Do Not Disturb suppresses most original banners. Say **“Read my last notification”** for its sender, title, and message in the speech bubble. **“Open it”** after a read launches the source app for that item. If you ask to **“Open the notification”** first, Nyxie opens the saved item in her notification side panel. Say **“Open the app”** to launch the source directly, or **“Open the link in the notification”** to open a link it contains. Acting on a notification keeps the saved copy in Nyxie's local inbox.

## Rebuild the installed app

From the repository root, run:

```powershell
.\tools\build-notification-package.ps1 -Install
```

If Windows reports that the local development signer is not trusted on a new account, review the signing certificate and use the trust option described in [README.md](README.md#notifications). Build and flash instructions for the optional ESP32 desk display are in [vault/Ops/Build and Flash.md](vault/Ops/Build%20and%20Flash.md); the Windows app does not connect to it by default.
