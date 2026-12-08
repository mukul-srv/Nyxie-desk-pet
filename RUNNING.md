# Running Nyxie

Nyxie is the installed Windows desktop pet and voice-first local task helper. The detailed setup, assistant actions, notification relay, model constraints, and the full acceptance checklist are in [README.md](README.md).

## Start a conversation

1. Launch **Nyxie** from the Windows Start menu.
2. Say **“Nyxie,” “Nyx,” or “Nixie”** and pause for the trill or listening dots. Try **“How are you?”**, **“Open File Explorer”**, or **“What time is it?”**
3. Start Ollama from the Windows Start menu when you want open-ended local chat. Direct app commands, routines, notification commands, and explicit internet lookups work with Ollama closed.

Tap Nyxie to pet her. She cycles through a head scritch, a peek, a yarn hunt, a paw wash, and a box ambush. When she is idle, hover briefly for a quiet slow blink. Right-click **Play with Nyxie** or open the **Pet** page to request a catnap, butterfly watch, or costume trick. You can also say **“Nyxie, take a nap”**, **“watch a butterfly”**, or **“show off your costume.”** Call her or drag her to interrupt an activity. **Settings → Nyxie → Play on her own** controls quiet idle activities. Windows reduced-motion settings stop automatic scenes and use still poses or effects for requested play. **Cat sounds** and **Spoken replies** can be set separately.

English recognition uses the compact Moonshine model by default. In **Settings → Voice conversation → Speech recognition language**, choose **Hindi** or **English and Hindi (automatic)** for Hindi or Hinglish input. Casual phrasing such as **“could you pull up my downloads folder”** works. These use the multilingual Nemotron model. Recognition runs locally on one CPU thread and loads only the selected model. Replies are English by default. Ask for Hinglish for an English-led reply in Latin letters.

The bubble shows listening dots and updates the transcript as speech is recognized. After about 2.5 seconds of quiet, Nyxie sends the command and clears the dots. After replying, she accepts a follow-up briefly and shows the dots again when she hears speech. Say **“Nyxie”**, **“Nyx”**, or **“Nixie”** during speech to interrupt her. **Cat sounds** and **Spoken replies** can be set separately.

To reposition her, drag along an edge and ease the pointer toward a corner; Nyxie snaps flush to both edges. Right-click **Roam around the monitor** to start or pause her slow perimeter walk.

**Tuck away between messages** holds the pet at her current dock. Hover over the visible edge strip to reveal her. She stays out while the pointer is over the dock. **Eyes follow mouse** moves her pupils during her rigged poses. Turn it off to keep her neutral gaze.

Right-click **Notch style** or open the **Pet** page to choose **Classic**, **Capsule**, **Pixel Arcade**, or **Chisel**. The frame shapes its exposed corners as she moves between monitor edges. Pixel Arcade uses stepped corners and pixelated sprites. Chisel uses angled cuts.

Open **Costumes** to dress Nyxie as one of nine outfits (Star Ranger, Clockwork Knight, Storm Sailor and others) or choose **Classic Nyxie** for her regular look. She keeps the headpiece and outfit while she walks, sleeps, and plays; in the box only the headpiece shows. **Speech bubble** has separate controls for width, text size, and typeface. Those choices and a pinned position are saved locally.

Nyxie loads transcription after a wake word or new notification. The first command after idle may take a moment while the model loads. You can speak while it loads. To keep the microphone and use bubbles plus cat sounds, turn off **Spoken replies** in Settings.

## WhatsApp

Say **“Nyxie, open WhatsApp and text Arpit hi”** or **“send a message to Arpit Walia saying I'm late.”** Nyxie looks for the name in this order:

1. Contacts you saved in **Settings → WhatsApp contacts**.
2. Contacts imported there from a `.vcf` file (export it from your phone or Google Contacts). Give your country code, such as +91, for numbers saved without one. The list stays on this PC.
3. A spoken number: **“text plus 91 98765 43210 saying on my way.”**
4. Otherwise she searches for the name inside WhatsApp, and types only if exactly one chat matches.

She opens the draft and waits. Check the name at the top of the chat, then say **“send it”** or **“cancel”**.

## Chrome and Brave profiles

Nyxie opens Chrome and Brave straight into a profile, so you skip the profile picker. If there is more than one profile she asks first: **“Which Chrome profile: Home, Work or Study?”** Answer with a name or part of it, or **“the second one”**; **“cancel”** drops it, and so does any other request. The question lasts about 45 seconds. Name the profile up front to skip it: **“open Chrome work”** or **“open Brave personal profile”**. If the name fits no profile or several, she lists them and opens nothing. The same question comes before a web page or search when Chrome or Brave is your default browser. Routines cannot ask, so they use the profile you used last.

## When she mishears a command

If a spoken request is not a command but clearly has one inside it, Nyxie asks first: **“Did you mean: open Notepad?”** Say **“yes”** to run exactly that, **“no”** to say it again (no wake word needed), or **“just answer”** to send your original words to the local model. Any other command replaces the question, which lasts about 45 seconds. She only suggests things she can check, such as an installed app, a known folder, a saved contact or a visible button. She never guesses sending, confirming, deleting, closing, typing or “tell Claude”, and a guess still asks for the usual confirmation. Typed chat is not guessed.

## Teach Nyxie

If Nyxie keeps writing a name, your city or “Nyxie” wrongly, teach her. In **Settings → Teach Nyxie**, write what you mean, press **Teach**, and say it each time she asks (three times). No wake word is needed, and nothing said during teaching runs as a command. The wake word microphone must be on.

She saves each different way the recognizer wrote it in `heard.json` on this PC, and swaps it for your word in later voice requests. Typed chat is not changed. Learned forms of “Nyxie” are only swapped at the start of a request. Command words (such as “open” or “stop”), very short sounds, and names of apps, folders, browser profiles and other contacts are never learned (Settings says why one was skipped), and learned words cannot add a confirmation or a “tell Claude” request. Remove an entry from the same list. This does not train the speech model.

## Working inside apps

She acts in the app you used last.

- **“Click New Chat”**, **“press the Play button”**
- **“Press escape”**, **“go back”**, **“new tab”**, **“select all”**, **“undo”**
- **“Type see you at five”** (she never presses Enter for you)
- **“Scroll down”**
- **“Open Calculator and click Five”**, **“open Microsoft Edge and type lunar eclipse”**
- **“Open my Downloads folder”** or **“Downloads folder kholo”**

Clicks such as Delete, Send, Pay or Allow, the Enter, Space, Delete and Backspace keys, closing a tab, and anything in a terminal, Claude or Codex wait for **“confirm”** or **“cancel”**. Text goes to Claude only when you say **“tell Claude.”** Some apps do not expose their buttons to Windows; she says so instead of guessing.

## Life on the screen

- She watches the pointer, ducks when it flicks past, purrs when rubbed back and forth, perks up after a few seconds of typing and starts when a notification arrives. Only the pointer position and the time of the last input are used; keys are never read.
- With "Play on her own" on, she does something every 16-36 seconds: stretch, loaf, wash, nap, hunt a toy, hide in a box, watch a butterfly, peek, yawn (more at night) or stroll a short way along the top or bottom edge, sit, and walk back to her docked spot. She does not stroll over the taskbar, toward the pointer, just after mouse use, or while "Roam around the monitor" is on (roaming already moves her).
- Silent text bubbles arrive every 3-6 minutes (chill: 10-18, max: 1.5-3), matched to the kind of app and the time of day. None appear during full-screen apps, focus mode, voice conversation, "Tuck away" or while another bubble is up. The lines are in `companion/assets/nyxie/lines.txt`.
- Reduced motion (Windows animation setting) stops these scenes, strolls, ducking, the startle and stroke movement (she still purrs). "Tuck away" also skips the startle.

## Weather, news and scores

Say **“my city is Pune”** once, then **“what's the weather”** or **“will it rain tomorrow.”** Also **“weather in Delhi”**, **“what's the news”**, **“any cricket news”**, **“what's the score of India vs Australia.”** Scores come as recent headlines, not a live scoreboard. **“Open source”** opens the page. Only these questions send your city (to Open-Meteo) or topic (to Google News).

## Routines and internet

- **“Open File Explorer then open Calculator”** runs both steps in order. Nyxie reports completed steps and stops at the first failure.
- **“Teach routine coding: open File Explorer then open Calculator then focus for 25 minutes.”** Review the proposed steps and say **“Save routine.”** Say **“Run routine coding”** later. Settings lists saved routines and provides Run and Forget controls. Steps can open a Start Menu app, an absolute file path, an HTTP(S) page, create a Notepad note, or start a focus timer. Use quotes around an argument containing “then.”
- **“Look up lunar eclipses online”** fetches a Wikipedia result. Say **“Open source”** to open the article. **“Search the web for lunar eclipses”** opens a general browser search. These send the explicit search topic to the respective provider.
- **“What did I miss?”** groups unread notification counts by app. Turn on **Settings → Windows notifications → Save alerts quietly while coding** to collect toasts without a bubble or follow-up prompt while Nyxie detects coding activity.

## Local helper

Opening an app uses its Start Menu name, including registered Windows apps without a shortcut file. Say **“Nyxie, open Calculator”** or **“Snipping Tool kholo”**. If Nyxie gets the app name wrong, follow up with **“I meant Calculator”**. She opens the corrected app and saves the earlier name locally after verifying the launch. You can review and remove these mappings in **Settings → Learned app names**. They apply only to plain app launch requests. The last recognized phrase is shown in **Settings → Voice conversation**.

Ask Nyxie to manage tasks and reminders, find local files, open a file or app, open browser tabs, or scroll. **“Open Notepad and type hello world”** saves the exact text to a fresh note in `%LOCALAPPDATA%\nyxie\notes` and brings its document to the front. **“Open Notepad”** followed immediately by **“type hello world”** does the same. With other apps, she types only into a normal text box she can verify.

Content search covers PDF, Word, Excel and PowerPoint files in Documents, Desktop and Downloads, using the Windows Search index when it is on.

For Claude, focus the desktop app's blank composer and say **“tell Claude”** followed by your text. Nyxie can place it in a composer Windows exposes and can verify. Review the draft before sending. To approve a supported coding prompt, have the prompt visible, ask Nyxie to approve it, and use Confirm in her chat. Nyxie rechecks the same approval control before activating it.

Simple actions go straight to Windows or the planner. Nyxie calls Ollama for requests that need it and uses a short idle window so the model releases memory between conversations.

**Settings → Saved replies and tool phrases** lets Nyxie reuse Ollama answers to standalone knowledge questions, even after a restart. A repeat such as **“What is photosynthesis?”** can be answered without Ollama. Small talk like **“How are you?”** is handled directly.

When Ollama correctly maps a request to a file-name search, a file-content search, or an app launch, Nyxie can save the phrasing with a slot for the target. For example, after **“In my local files, search document contents for sprint planning”** succeeds, **“In my local files, search document contents for design review”** can run a fresh search without Ollama. Nyxie stores up to 64 tool phrases and up to 160 standalone answers for seven days per answer. Use **Clear saved replies and phrases** to erase the cache in `%APPDATA%\nyxie\reply-cache.json`.

Nyxie's notification relay captures Windows app toasts with the user-approved `UserNotificationListener` permission. To stop the original pop-ups, turn on **Settings → Windows notifications → Hide Windows pop-ups for apps Nyxie relays**. Say **“Read my last notification”** for its sender, title, and message in the speech bubble. **“Open it”** after a read launches the source app for that item. If you ask to **“Open the notification”** first, Nyxie opens the saved item in her notification side panel. Say **“Open the app”** to launch the source directly, or **“Open the link in the notification”** to open a link it contains. Acting on a notification keeps the saved copy in Nyxie's local inbox.

## Rebuild the installed app

From the repository root, run:

```powershell
.\tools\build-notification-package.ps1 -Install
```

If Windows reports that the local development signer is not trusted on a new account, review the signing certificate and use the trust option described in [README.md](README.md#notifications). The optional ESP32 desk display code is in `firmware/`; the Windows app does not connect to it by default.
