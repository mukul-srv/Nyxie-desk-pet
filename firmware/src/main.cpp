// Desk Pet firmware: Tabbie-style eyes + hype panel, controlled over WiFi by the
// Rust laptop companion (companion/) and the built-in web app.
//
// HTTP API (port 80, JSON bodies with Content-Type: application/json):
//   GET  /                web app (settings, moods, pomodoro)
//   GET  /api/status      live state
//   GET  /api/settings    | POST /api/settings  {flip,theme,eye,accent,brows,quirks,lyrics,hype,name,pomo_focus,pomo_break}
//   POST /api/state       companion update (see StateMsg / companion/src/main.rs)
//   POST /api/say         {"text":"LET'S GO","mood":"excited","ms":6000}
//   POST /api/mood        {"mood":"love","ms":5000}
//   POST /api/anim        {"name":"lookaround|curious|wiggle|yawn|peek"}
//   POST /api/claude      {"state":"working|waiting|done|none","project":"bell"}
//   POST /api/pomodoro    {"action":"start|stop|skip"}
//   POST /api/art         {"data":"<base64 56x56 big-endian RGB565>"}
//   POST /api/frame       multipart JPEG (<= 14 KB safe, <= 320x240): full-screen media mode
//   POST /api/media       {"action":"stop"} leave media mode

#include <Arduino.h>
#include <ArduinoJson.h>
#include <ArduinoOTA.h>
#include <ESPmDNS.h>
#include <Preferences.h>
#include <TFT_eSPI.h>
#include <WebServer.h>
#include <WiFi.h>
#include <WiFiManager.h>
#include <mbedtls/base64.h>
#include <TJpg_Decoder.h>

#include "brain.h"
#include "character.h"
#include "config.h"
#include "eyes.h"
#include "music.h"
#include "views.h"
#include "panel.h"
#include "settings.h"
#include "webapp.h"

// The loop task runs the web server, the JPEG decoder and the frame stream: 8 KB (default)
// was not enough headroom for media (panics while streaming).
SET_LOOP_TASK_STACK_SIZE(16 * 1024);

// Crash breadcrumb: survives a panic reset (RTC memory), reported by /api/diag as "crash_phase".
// 1 http  2 frame stream  3 frame decode  4 brain  5 eyes.update  6 music view  7 character face
// 8 eyes.draw  9 themed back  10 themed front  11 panel  12 push face  0 idle
// 20.. HTTP handlers (20 state, 40 brain.apply, 41 state reply, 21 say, 22 view, 26 anim, 29 art,
// 30/31 frame, 33 config, 34 settings), see PHASE() calls.
RTC_NOINIT_ATTR static uint32_t g_phase;
static uint32_t g_crashPhase = 0;
#define PHASE(n) (g_phase = (n))

static TFT_eSPI tft;
static TFT_eSprite top(&tft);  // 320x150 canvas for face / vinyl view
static Eyes eyes;
static NowPlaying music(tft);
static Panel panel(tft, music);
static Brain brain(eyes, panel, music);
static WebServer server(80);
static WiFiManager wm;
static Preferences prefs;

static bool g_netUp = false;

// Character face (persona with a trained voice) + talking flag, from /api/state.
static Character g_char = Character::None;
static uint8_t g_faceStyle = 0;  // 0 character, 1 themed eyes, 2 vanilla eyes
static CharFace g_charFace;

// Media mode: JPEG frames streamed from the companion, drawn straight to the panel.
static bool g_media = false;
static uint8_t *g_jpg = nullptr;
static bool g_jpgInSprite = false;  // g_jpg points into the face sprite (not malloc'd)
static size_t g_jpgLen = 0, g_jpgCap = 0;
// Frame buffer: taken when media starts (largest size that fits), freed on exit.
// Reserving it at boot starved WiFi and crash-looped the board (2026-12-04).
static constexpr size_t kJpgMax = 11000;  // heap fallback only (8-bit sprite); companion keeps video frames <= 10.5 KB
static uint32_t g_lastFrameAt = 0;
static bool g_otaActive = false;
static bool g_topOk = false;
static uint32_t g_lastFrame = 0;
static View g_lastView = View::Face;
static uint32_t g_viewSwitchAt = 0;

// Face-full layout: 0 = face on top + info panel, 1 = face centred on the whole
// screen. The panel slides in only while it has something to say.
static float g_full = 0.0f;
static int g_topY = 0;
static uint32_t g_layoutAt = 0;
constexpr int kFullTopY = (SCREEN_H - EYES_H) / 2;  // 45
constexpr float kLayoutMs = 380.0f;

constexpr uint16_t kClaudeOrange = 0xD3AA;

// ---------------------------------------------------------------- rendering

static void applyLook() {
  tft.setRotation(g_settings.rotation);
  tft.fillScreen(TFT_BLACK);
  eyes.setBaseColor(g_settings.eyeColor ? g_settings.eyeColor : COL_MONO);  // theme colour (was forced white)
  panel.markDirty();
}

static void drawClaudeBadge(uint32_t now) {
  const ClaudeState st = brain.claude();
  if (st == ClaudeState::None) return;
  const bool waiting = st == ClaudeState::Waiting;
  const float pulse = waiting ? 0.5f + 0.5f * sinf(now / 200.0f) : 0;
  const int r = waiting ? 9 + static_cast<int>(4 * pulse) : 8;
  const float spin = now / (waiting ? 700.0f : 260.0f);
  const int cx = 298, cy = 20;
  for (int i = 0; i < 4; i++) {
    const float a = i * PI / 4 + spin;
    const float dx = cosf(a) * r, dy = sinf(a) * r;
    top.drawWideLine(cx - dx, cy - dy, cx + dx, cy + dy, 3, kClaudeOrange, TFT_BLACK);
  }
  if (!waiting) {
    // Three "thinking" dots.
    for (int i = 0; i < 3; i++) {
      const bool lit = ((now / 300) % 3) == static_cast<uint32_t>(i);
      top.fillSmoothCircle(270 + i * 8, cy, 2, lit ? kClaudeOrange : COL_DIM, TFT_BLACK);
    }
  }
}

static void renderTop(uint32_t now) {
  if (!g_topOk) return;
  const View view = brain.topView(now);
  static bool lifeOk = false;
  static uint32_t lifeDrawnAt = 0;
  if (view == View::Life) {
    panel.setHidden(true);
    // Redraw on entry, then every 10 min (or until the clock syncs).
    if (g_lastView != View::Life || now - lifeDrawnAt > (lifeOk ? 600000UL : 2000UL)) {
      lifeOk = drawLifeFull(tft);
      lifeDrawnAt = now;
    }
    g_lastView = View::Life;
    tickLife(tft, now);
    return;
  }
  if (g_lastView == View::Life) {
    tft.fillScreen(TFT_BLACK);
    g_topY = -1000;  // force the layout to repaint margins
    panel.markDirty();
  }
  if (view != g_lastView) {
    g_lastView = view;
    g_viewSwitchAt = now;
  }
  const bool musicView = view == View::Music || view == View::Focus;

  // Layout: slide the face down to centre when the panel has nothing to show.
  const bool wantPanel = panel.wantsVisible(now, musicView);
  const float dt = g_layoutAt ? static_cast<float>(now - g_layoutAt) : 0.0f;
  g_layoutAt = now;
  const float step = dt / kLayoutMs;
  g_full = wantPanel ? max(0.0f, g_full - step) : min(1.0f, g_full + step);
  panel.setHidden(!wantPanel || g_full > 0.0f);
  const float e = g_full * g_full * (3 - 2 * g_full);
  const int topY = static_cast<int>(kFullTopY * e + 0.5f);
  if (topY != g_topY || (g_full > 0.0f && g_full < 1.0f)) {
    if (topY > 0) tft.fillRect(0, 0, SCREEN_W, topY, TFT_BLACK);
    if (topY + EYES_H < SCREEN_H) tft.fillRect(0, topY + EYES_H, SCREEN_W, SCREEN_H - topY - EYES_H, TFT_BLACK);
    g_topY = topY;
  }

  top.fillSprite(TFT_BLACK);
  if (view == View::Music) {
    PHASE(6);
    music.drawTop(top, now);
  } else if (view == View::Clock) {
    drawClockView(top, brain, now);
  } else if (view == View::Focus) {
    drawFocusView(top, brain, now);
  } else {
    const bool themed = g_faceStyle == 1 && g_char != Character::None;
    if (g_faceStyle == 0 && g_char != Character::None) {
      PHASE(7);
      g_charFace.draw(top, g_char, EYES_W / 2, static_cast<int>(82 - 4 * e), 0.88f, brain.currentMood(), now, eyes.expr());
    } else {
      const int ey = static_cast<int>(84 - 6 * e);
      const float es = 1.0f + 0.08f * e;
      uint16_t tint = 0, brow = 0;
      const bool hasTint = themed && themedTint(g_char, tint);
      const bool hasBrow = themed && themedBrow(g_char, brow);
      eyes.setTint(hasTint, tint, hasBrow, brow);
      eyes.setMouth(!themed);
      eyes.setEyeScale(themed ? themedEyeScale(g_char) : 1.0f);
      // Themed faces need head room on the 150 px canvas: a bit smaller overall.
      const float k = themed ? 0.78f : es;
      CharAnim a{};
      if (themed) {
        a = g_charFace.anim(brain.currentMood(), now);
        a.joy = max(a.joy, eyes.expr().happy);  // laugh / love also lift moustache, wobble antennae
      }
      PHASE(8);
      eyes.draw(top, EYES_W / 2, themed ? 80 : ey, k);
      if (themed) {
        // After the eyes: the face fills only what is still black, so lid / smile cut-outs
        // show the helmet / skin behind them, and it sits on this frame's eye position.
        PHASE(9);
        drawThemedBack(top, g_char, eyes.geo(), k, a);
        PHASE(10);
        drawThemedFront(top, g_char, eyes.geo(), k, a);
      }
    }
    drawClaudeBadge(now);
  }

  // Curtain reveal when switching between face and vinyl.
  const uint32_t t = now - g_viewSwitchAt;
  if (g_viewSwitchAt && t < 260) {
    const int cover = static_cast<int>(EYES_H * (1.0f - t / 260.0f));
    top.fillRect(0, EYES_H - cover, EYES_W, cover, TFT_BLACK);
  }
  PHASE(12);
  top.pushSprite(0, g_topY);
  PHASE(0);
}

// ---------------------------------------------------------------- http helpers

static bool parseBody(JsonDocument &doc) {
  if (!server.hasArg("plain")) {
    server.send(400, "application/json", "{\"ok\":false,\"err\":\"no body\"}");
    return false;
  }
  const DeserializationError err = deserializeJson(doc, server.arg("plain"));
  if (err) {
    server.send(400, "application/json", String("{\"ok\":false,\"err\":\"") + err.c_str() + "\"}");
    return false;
  }
  return true;
}

static Mood moodOr(JsonVariantConst v, Mood fallback) {
  Mood m = fallback;
  if (v.is<const char *>()) moodFromString(String(v.as<const char *>()), m);
  return m;
}

static void sendOk() { server.send(200, "application/json", "{\"ok\":true}"); }
static void sendErr(const char *e) { server.send(400, "application/json", String("{\"ok\":false,\"err\":\"") + e + "\"}"); }

// ---------------------------------------------------------------- routes

static void handleState() {
  PHASE(20);
  JsonDocument doc;
  if (!parseBody(doc)) return;

  StateMsg msg;
  JsonVariantConst act = doc["activity"];
  if (!act.isNull()) {
    msg.hasActivity = true;
    msg.label = act["label"] | "";
    msg.category = act["category"] | "other";
    msg.minutes = act["minutes"] | 0;
  }
  JsonVariantConst mus = doc["music"];
  if (!mus.isNull()) {
    msg.hasMusic = true;
    msg.playing = mus["playing"] | false;
    msg.track = mus["track"] | "";
    msg.artist = mus["artist"] | "";
    msg.posMs = mus["position_ms"] | 0;
    msg.durMs = mus["duration_ms"] | 0;
    uint16_t c;
    if (Settings::fromHex(mus["color"] | "", c)) msg.color = c;
  }
  JsonVariantConst lyr = doc["lyrics"];
  if (!lyr.isNull()) {
    msg.hasLyrics = true;
    msg.lyricCur = lyr["cur"] | "";
    msg.lyricNext = lyr["next"] | "";
    msg.lyricLineMs = lyr["line_ms"] | 0;
  }
  JsonVariantConst task = doc["task"];
  if (!task.isNull()) {
    msg.hasTask = true;
    msg.taskTitle = task["title"] | "";
    msg.taskEst = task["est_min"] | 0;
    msg.tasksLeft = task["left"] | 0;
  }
  if (doc["mood"].is<const char *>()) msg.hasMood = moodFromString(String(doc["mood"].as<const char *>()), msg.mood);
  JsonVariantConst say = doc["say"];
  if (say["text"].is<const char *>()) {
    msg.hasSay = true;
    msg.sayText = say["text"].as<const char *>();
    msg.sayMood = moodOr(say["mood"], Mood::Excited);
    msg.sayMs = say["ms"] | 6000;
  }
  if (doc["persona"].is<const char *>()) g_char = characterFromPersona(String(doc["persona"].as<const char *>()));
  if (!doc["talk"].isNull()) g_charFace.setTalking(doc["talk"] | false);
  if (doc["face"].is<const char *>()) {
    const String f = doc["face"].as<const char *>();
    g_faceStyle = f == "themed" ? 1 : (f == "classic" ? 2 : 0);
  }
  PHASE(40);
  brain.apply(msg);
  PHASE(41);
  server.send(200, "application/json", "{\"ok\":true,\"events\":" + brain.takeEventsJson() + "}");
}

// ---------------------------------------------------------------- media mode

// This clone panel garbles small address windows (the decoder's 16x16 tiles came out as
// noise / stripes), while full-width pushes are fine (everything else is drawn that way).
// So tiles are gathered into a full-width strip and each MCU row is pushed in one go.
static constexpr int kStripRows = 16;  // tallest MCU (4:2:0)
static constexpr size_t kStripBytes = SCREEN_W * kStripRows * 2;
static constexpr size_t kJpgSpriteMax = 48000;  // inside the 96 KB face sprite, after the strip
static uint16_t *g_strip = nullptr;  // borrows the face sprite's buffer (the face isn't drawn in media mode)
static int g_imgX0 = 0, g_imgX1 = SCREEN_W;  // image span on screen this frame

static bool jpgToTft(int16_t x, int16_t y, uint16_t w, uint16_t h, uint16_t *bmp) {
  if (y >= SCREEN_H) return false;
  if (!g_strip) {
    tft.pushImage(x, y, w, h, bmp);
    return true;
  }
  if (x <= g_imgX0) memset(g_strip, 0, SCREEN_W * kStripRows * 2);  // new MCU row: black margins
  const int rows = min((int)h, kStripRows);
  for (int r = 0; r < rows; r++) {
    const int x0 = max(0, (int)x), x1 = min(SCREEN_W, x + (int)w);
    if (x1 > x0) memcpy(g_strip + r * SCREEN_W + x0, bmp + r * w + (x0 - x), (x1 - x0) * 2);
  }
  if (x + w >= g_imgX1) tft.pushImage(0, y, SCREEN_W, min(rows, SCREEN_H - y), g_strip);  // row complete
  return true;
}

static void mediaStop() {
  if (!g_jpgInSprite) free(g_jpg);  // always: a failed first frame must not leak the buffer
  g_jpgInSprite = false;
  g_jpg = nullptr;
  g_jpgCap = 0;
  if (!g_media) return;
  g_media = false;
  tft.fillScreen(TFT_BLACK);
  g_topY = -1000;
  panel.markDirty();
}

// Frame buffer: the 96 KB face sprite is idle in media mode, so the JPEG goes there (after
// the decode strip). No heap needed (it was fragmenting); heap fallback for an 8-bit sprite.
static size_t jpgBuffer() {
  if (!g_jpg && g_topOk && top.getColorDepth() == 16) {
    g_jpg = static_cast<uint8_t *>(top.getPointer()) + kStripBytes;
    g_jpgCap = kJpgSpriteMax;
    g_jpgInSprite = true;
  }
  if (!g_jpg && heap_caps_get_largest_free_block(MALLOC_CAP_8BIT) >= kJpgMax + 2048) {  // keep room for WiFi
    g_jpg = static_cast<uint8_t *>(malloc(kJpgMax));
    g_jpgCap = g_jpg ? kJpgMax : 0;
    g_jpgInSprite = false;
  }
  return g_jpg ? g_jpgCap : 0;
}

// Draws the JPEG in g_jpg (enters media mode). Returns the decoder result (0 = ok).
static int showJpg(size_t len) {
  g_lastFrameAt = millis();
  if (!g_media) {
    g_media = true;
    tft.fillScreen(TFT_BLACK);
  }
  uint16_t w = 0, h = 0;
  TJpgDec.getJpgSize(&w, &h, g_jpg, len);
  g_strip = (g_topOk && top.getColorDepth() == 16) ? static_cast<uint16_t *>(top.getPointer()) : nullptr;
  const int x = max(0, (SCREEN_W - (int)w) / 2), y = max(0, (SCREEN_H - (int)h) / 2);
  g_imgX0 = x;
  g_imgX1 = min(SCREEN_W, x + (int)w);
  PHASE(3);
  const int jr = TJpgDec.drawJpg(x, y, g_jpg, len);
  PHASE(0);
  return jr;
}

static void handleFrameUpload() {
  PHASE(31);
  HTTPUpload &up = server.upload();
  if (up.status == UPLOAD_FILE_START) {
    g_jpgLen = 0;
    jpgBuffer();
  } else if (up.status == UPLOAD_FILE_WRITE) {
    if (g_jpg && g_jpgLen + up.currentSize <= g_jpgCap) memcpy(g_jpg + g_jpgLen, up.buf, up.currentSize);
    g_jpgLen += up.currentSize;
  }
}

static void handleFrame() {
  PHASE(30);
  if (!g_jpg) return sendErr("no memory");
  if (g_jpgLen == 0 || g_jpgLen > g_jpgCap) {
    if (!g_media) mediaStop();  // frees the buffer
    return sendErr("bad frame");
  }
  const int jr = showJpg(g_jpgLen);
  server.send(200, "application/json", String("{\"ok\":") + (jr == 0 ? "true" : "false") + ",\"jr\":" + jr + "}");
}

// Raw link on TCP port 81 (the companion's path for anything big):
//   [type u8][u32 little-endian length][bytes]  ->  1 byte reply: 'K' ok, 'E' error.
//   type 'J' = JPEG frame (media mode), 'A' = album art (ART_SIZE^2 big-endian RGB565).
// One persistent connection, no HTTP parsing: the WebServer crashed reading big bodies
// (album art JSON put the robot in a boot loop; multipart frames crashed it now and then).
static WiFiServer g_frameSrv(81);
static WiFiClient g_frameCli;
static uint8_t g_artBuf[ART_SIZE * ART_SIZE * 2];

// Reads exactly len bytes into dst (or drains them if dst is null). False on timeout / drop.
static bool readExact(uint8_t *dst, size_t len) {
  size_t got = 0;
  uint32_t last = millis();
  while (got < len && g_frameCli.connected() && millis() - last < 2000) {
    const int avail = g_frameCli.available();
    if (avail <= 0) {
      delay(1);
      continue;
    }
    uint8_t sink[256];
    const size_t want = min((size_t)avail, len - got);
    const int n = dst ? g_frameCli.read(dst + got, want) : g_frameCli.read(sink, min(want, sizeof(sink)));
    if (n > 0) {
      got += n;
      last = millis();
    }
  }
  return got == len;
}

static void pollFrameStream() {
  // A newer client wins: a laptop that slept can leave a dead socket "connected".
  WiFiClient c = g_frameSrv.available();
  if (c) {
    g_frameCli.stop();
    g_frameCli = c;
    g_frameCli.setNoDelay(true);
  }
  if (!g_frameCli || !g_frameCli.connected()) return;
  if (g_frameCli.available() < 5) return;
  uint8_t hdr[5];
  if (!readExact(hdr, 5)) return g_frameCli.stop();
  const uint8_t type = hdr[0];
  uint32_t len;
  memcpy(&len, hdr + 1, 4);
  bool ok = false;
  if (type == 'A') {
    const bool fits = len == sizeof(g_artBuf);
    if (!readExact(fits ? g_artBuf : nullptr, len)) return g_frameCli.stop();
    ok = fits && music.setArt(g_artBuf, len);
  } else if (type == 'J') {
    const size_t cap = jpgBuffer();
    const bool fits = len > 0 && len <= cap;
    if (!readExact(fits ? g_jpg : nullptr, len)) {
      g_frameCli.stop();
      if (!g_media) mediaStop();
      return;
    }
    ok = fits && showJpg(len) == 0;
    if (!ok && !g_media) mediaStop();
  } else {
    return g_frameCli.stop();  // unknown: resync by reconnecting
  }
  g_frameCli.write(ok ? 'K' : 'E');
}

static void handleMedia() {
  PHASE(32);
  JsonDocument doc;
  if (!parseBody(doc)) return;
  mediaStop();
  server.send(200, "application/json", "{\"ok\":true}");
}

static void handleView() {
  PHASE(22);
  JsonDocument doc;
  if (!parseBody(doc)) return;
  const String v = doc["view"] | "next";
  const uint32_t now = millis();
  mediaStop();  // picking a screen leaves media mode
  if (v == "next") brain.cycleView(now);
  else if (!brain.setView(v, now)) return sendErr("bad view");
  server.send(200, "application/json", String("{\"ok\":true,\"view\":\"") + viewName(brain.topView(now)) + "\"}");
}

static void handleTimer() {
  PHASE(23);
  JsonDocument doc;
  if (!parseBody(doc)) return;
  const String action = doc["action"] | "";
  const uint32_t secs = doc["seconds"] | 0;
  if (!brain.timer(action, secs)) return sendErr("bad timer action");
  if (action != "stop") brain.setView("focus", millis());
  sendOk();
}

static void handleStopwatch() {
  PHASE(24);
  JsonDocument doc;
  if (!parseBody(doc)) return;
  const String action = doc["action"] | "toggle";
  if (!brain.stopwatch(action)) return sendErr("bad stopwatch action");
  if (action != "reset" && action != "stop") brain.setView("focus", millis());
  sendOk();
}

static void handleSay() {
  PHASE(21);
  JsonDocument doc;
  if (!parseBody(doc)) return;
  const char *text = doc["text"] | "";
  if (!*text) return sendErr("text required");
  brain.say(text, moodOr(doc["mood"], Mood::Excited), doc["ms"] | 6000);
  sendOk();
}

static void handleMood() {
  PHASE(25);
  JsonDocument doc;
  if (!parseBody(doc)) return;
  Mood m;
  if (!doc["mood"].is<const char *>() || !moodFromString(String(doc["mood"].as<const char *>()), m)) {
    return sendErr("unknown mood");
  }
  brain.setTempMood(m, constrain(static_cast<uint32_t>(doc["ms"] | 5000), 500UL, 60000UL));
  sendOk();
}

static void handleAnim() {
  PHASE(26);
  JsonDocument doc;
  if (!parseBody(doc)) return;
  const String n = doc["name"] | "";
  const IdleAnim a = animFromName(n);
  if (a == IdleAnim::None) return sendErr("unknown anim");
  eyes.play(a);
  sendOk();
}

static void handleClaude() {
  PHASE(27);
  JsonDocument doc;
  if (!parseBody(doc)) return;
  brain.setClaude(doc["state"] | "none", doc["project"] | "");
  sendOk();
}

static void handlePomodoro() {
  PHASE(28);
  JsonDocument doc;
  if (!parseBody(doc)) return;
  if (!brain.pomodoro(doc["action"] | "")) return sendErr("bad action");
  sendOk();
}

static void handleArt() {
  PHASE(29);
  JsonDocument doc;
  if (!parseBody(doc)) return;
  const char *b64 = doc["data"] | "";
  const size_t need = ART_SIZE * ART_SIZE * 2;
  static uint8_t buf[ART_SIZE * ART_SIZE * 2 + 4];
  size_t olen = 0;
  const int rc = mbedtls_base64_decode(buf, sizeof(buf), &olen, reinterpret_cast<const unsigned char *>(b64),
                                       strlen(b64));
  if (rc != 0 || olen != need || !music.setArt(buf, olen)) return sendErr("bad art");
  sendOk();
}

static void handleSettingsGet() {
  PHASE(35); server.send(200, "application/json", g_settings.toJson()); 
}

static void handleSettingsPost() {
  PHASE(34);
  JsonDocument doc;
  if (!parseBody(doc)) return;
  const uint8_t oldRot = g_settings.rotation;
  if (g_settings.apply(doc.as<JsonVariantConst>())) {
    g_settings.save(prefs);
    if (g_settings.rotation != oldRot) applyLook();
    eyes.setBaseColor(g_settings.eyeColor ? g_settings.eyeColor : COL_MONO);
    panel.markDirty();
  }
  server.send(200, "application/json", g_settings.toJson());
}

// Legacy v1 endpoint: {"rotation":1|3,"name":"..."}
static void handleConfig() {
  PHASE(33);
  JsonDocument doc;
  if (!parseBody(doc)) return;
  JsonDocument mapped;
  if (doc["rotation"].is<int>()) mapped["flip"] = doc["rotation"].as<int>() == 3;
  if (doc["name"].is<const char *>()) mapped["name"] = doc["name"];
  const uint8_t oldRot = g_settings.rotation;
  if (g_settings.apply(mapped.as<JsonVariantConst>())) {
    g_settings.save(prefs);
    if (g_settings.rotation != oldRot) applyLook();
  }
  sendOk();
}

// ---------------------------------------------------------------- network

static void onNetworkUp() {
  g_netUp = true;
  configTime(TZ_OFFSET_S, 0, "pool.ntp.org", "time.google.com");

  MDNS.begin(PET_HOSTNAME);
  MDNS.addService("http", "tcp", 80);

  ArduinoOTA.setHostname(PET_HOSTNAME);
  ArduinoOTA.setPassword(PET_OTA_PASSWORD);
  ArduinoOTA.onStart([]() {
    g_otaActive = true;
    tft.fillScreen(TFT_BLACK);
    tft.setTextDatum(MC_DATUM);
    tft.setTextColor(COL_MONO, TFT_BLACK);
    tft.drawString("Updating...", SCREEN_W / 2, SCREEN_H / 2 - 18, 4);
    tft.drawRoundRect(40, SCREEN_H / 2 + 8, SCREEN_W - 80, 12, 6, COL_DIM);
  });
  ArduinoOTA.onProgress([](unsigned int done, unsigned int total) {
    const int w = static_cast<int>((static_cast<uint64_t>(SCREEN_W - 84) * done) / total);
    tft.fillRoundRect(42, SCREEN_H / 2 + 10, max(8, w), 8, 4, COL_MONO);
  });
  ArduinoOTA.onError([](ota_error_t e) {
    Serial.printf("[ota] error %u\n", e);
    g_otaActive = false;
    tft.fillScreen(TFT_BLACK);
    panel.markDirty();
  });
  ArduinoOTA.begin();
  g_frameSrv.begin();
  g_frameSrv.setNoDelay(true);

  server.on("/", HTTP_GET, []() {
    PHASE(37);
    server.send_P(200, "text/html", kWebApp);
  });
  server.on("/api/status", HTTP_GET, []() {
    PHASE(36);
    server.send(200, "application/json", brain.statusJson(millis()));
  });
  // Why the last reset happened (1 power-on, 3 software, 4 panic/crash, 5-7 watchdog, 9 brownout).
  server.on("/api/diag", HTTP_GET, []() {
    PHASE(38);
    server.send(200, "application/json", String("{\"ok\":true,\"reset\":") + (int)esp_reset_reason() + ",\"heap\":" + ESP.getFreeHeap() +
                                             ",\"maxblk\":" + heap_caps_get_largest_free_block(MALLOC_CAP_8BIT) + ",\"up\":" + millis() / 1000 +
                                             ",\"stack_free\":" + uxTaskGetStackHighWaterMark(nullptr) + ",\"crash_phase\":" + g_crashPhase + "}");
  });
  server.on("/api/settings", HTTP_GET, handleSettingsGet);
  server.on("/api/settings", HTTP_POST, handleSettingsPost);
  server.on("/api/state", HTTP_POST, handleState);
  server.on("/api/say", HTTP_POST, handleSay);
  server.on("/api/view", HTTP_POST, handleView);
  server.on("/api/timer", HTTP_POST, handleTimer);
  server.on("/api/stopwatch", HTTP_POST, handleStopwatch);
  server.on("/api/mood", HTTP_POST, handleMood);
  server.on("/api/anim", HTTP_POST, handleAnim);
  server.on("/api/claude", HTTP_POST, handleClaude);
  server.on("/api/pomodoro", HTTP_POST, handlePomodoro);
  server.on("/api/art", HTTP_POST, handleArt);
  server.on("/api/frame", HTTP_POST, handleFrame, handleFrameUpload);
  server.on("/api/media", HTTP_POST, handleMedia);
  server.on("/api/config", HTTP_POST, handleConfig);
  server.onNotFound([]() { server.send(404, "application/json", "{\"ok\":false}"); });
  server.begin();

  Serial.printf("[net] up: http://%s/  (%s.local)\n", WiFi.localIP().toString().c_str(), PET_HOSTNAME);
}

// ---------------------------------------------------------------- arduino

void setup() {
  g_crashPhase = (esp_reset_reason() == ESP_RST_PANIC) ? g_phase : 0;
  g_phase = 0;
  Serial.begin(115200);
  delay(100);

  prefs.begin("deskpet", false);
  g_settings.load(prefs);

  tft.init();
  tft.invertDisplay(true);  // this clone panel is inverted (see DEAD_ZONE_FIX_HISTORY.md)
  applyLook();

  // Allocate sprites before WiFi so the big buffers get contiguous RAM.
  top.setColorDepth(16);
  g_topOk = top.createSprite(EYES_W, EYES_H) != nullptr;
  if (!g_topOk) {
    top.setColorDepth(8);
    g_topOk = top.createSprite(EYES_W, EYES_H) != nullptr;
  }
  if (!panel.begin()) Serial.println("[panel] sprite alloc FAILED");
  TJpgDec.setJpgScale(1);
  TJpgDec.setSwapBytes(true);
  TJpgDec.setCallback(jpgToTft);
  if (!music.begin()) Serial.println("[music] art sprite alloc FAILED");
  Serial.printf("[mem] top=%d free heap: %u\n", g_topOk, ESP.getFreeHeap());

  eyes.openFromClosed();
  panel.peek(8000);  // greet with the info panel once, then the face takes over
  brain.begin();
  eyes.update(millis());
  renderTop(millis());
  panel.update(millis());

  WiFi.mode(WIFI_STA);
  WiFi.setHostname(PET_HOSTNAME);
  wm.setConnectTimeout(12);
  wm.setConnectRetries(2);
  wm.setConfigPortalBlocking(false);
  wm.setConfigPortalTimeout(0);
  wm.setTitle("Desk Pet");
  if (wm.autoConnect(PET_SETUP_AP)) {
    onNetworkUp();
  } else {
    Serial.println("[wifi] setup portal: join '" PET_SETUP_AP "' -> 192.168.4.1");
    brain.say("Join WiFi " PET_SETUP_AP " to set me up", Mood::Surprised, 15000);
  }
}

void loop() {
  if (g_netUp) {
    ArduinoOTA.handle();
    if (g_otaActive) return;
    PHASE(1);
    server.handleClient();
    PHASE(2);
    pollFrameStream();
    PHASE(0);
    // Laptop hotspot can vanish (Windows turns it off when idle); the
    // ESP32's own auto-reconnect sometimes gives up, so keep nudging it.
    static uint32_t lostAt = 0, lastTry = 0;
    if (WiFi.status() != WL_CONNECTED) {
      const uint32_t t = millis();
      if (!lostAt) lostAt = t;
      if (t - lostAt > 8000 && t - lastTry > 10000) {
        lastTry = t;
        Serial.println("[wifi] lost, reconnecting");
        WiFi.disconnect(false);
        WiFi.begin();
      }
    } else {
      lostAt = 0;
    }
  } else {
    wm.process();
    if (WiFi.status() == WL_CONNECTED) onNetworkUp();
  }

  const uint32_t now = millis();
  PHASE(4);
  brain.update(now);
  PHASE(5);
  eyes.update(now);
  PHASE(0);
  if (g_media) {  // companion owns the screen; 6 s without a frame = it's gone, take the screen back
    if (now - g_lastFrameAt > 6000) mediaStop();
    else return;
  }
  if (now - g_lastFrame >= EYE_FRAME_MS) {
    g_lastFrame = now;
    renderTop(now);
  }
  PHASE(11);
  panel.update(now);
  PHASE(0);
}
