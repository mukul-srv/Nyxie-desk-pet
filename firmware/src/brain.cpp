#include "brain.h"

#include <time.h>

#include "config.h"
#include "settings.h"

namespace {

uint32_t urand(uint32_t lo, uint32_t hi) { return lo + (esp_random() % (hi - lo + 1)); }

const char *const kOfflineLines[] = {
    "Let's go, %s!",        "You got this, %s.",      "Small steps. Big wins.",
    "Focus. Ship. Repeat.", "One more push, %s!",     "Proud of you, fr.",
    "Hydrate. Then dominate.", "Future you says thanks.",
};
constexpr size_t kOfflineLineCount = sizeof(kOfflineLines) / sizeof(kOfflineLines[0]);

// Rough syllable count: vowel groups.
uint16_t syllables(const String &s) {
  uint16_t n = 0;
  bool prevVowel = false;
  for (size_t i = 0; i < s.length(); i++) {
    const char c = tolower(s[i]);
    const bool v = strchr("aeiouy", c) != nullptr && c != 0;
    if (v && !prevVowel) n++;
    prevVowel = v;
  }
  return max<uint16_t>(n, s.length() ? 1 : 0);
}

constexpr uint32_t kClaudeWorkingExpire = 20UL * 60UL * 1000UL;
constexpr uint32_t kClaudeWaitingExpire = 30UL * 60UL * 1000UL;

}  // namespace

void Brain::begin() {
  const uint32_t now = millis();
  nextQuirk_ = now + 40000;
  nextAnim_ = now + 12000;
  nextOfflineHype_ = now + 10UL * 60UL * 1000UL;
  say("Hey " + g_settings.name + "! Let's go!", Mood::Excited, 5000);
}

bool Brain::helperOnline(uint32_t now) const {
  return lastSeen_ != 0 && (now - lastSeen_) < HELPER_TIMEOUT_MS;
}

void Brain::apply(const StateMsg &msg) {
  lastSeen_ = millis();
  if (msg.hasActivity) {
    category_ = msg.category;
    panel_.setActivity(msg.label, msg.category, msg.minutes);
  }
  if (msg.hasMusic) {
    music_.setTrack(msg.playing, msg.track, msg.artist, msg.posMs, msg.durMs,
                    COL_MONO);
  }
  if (msg.hasLyrics) music_.setLyrics(msg.lyricCur, msg.lyricNext, msg.lyricLineMs);
  if (msg.hasTask) {
    panel_.setTask(msg.taskTitle, msg.taskEst, msg.tasksLeft);
    taskTitle_ = msg.taskTitle;
    tasksLeft_ = msg.tasksLeft;
  }
  hasSuggested_ = msg.hasMood;
  if (msg.hasMood) suggested_ = msg.mood;
  if (msg.hasSay) say(msg.sayText, msg.sayMood, msg.sayMs);
}

void Brain::say(const String &text, Mood mood, uint32_t ms) {
  ms = constrain(ms, 1500UL, 20000UL);
  panel_.say(text, ms);
  setTempMood(mood, ms);
  switch (mood) {
    case Mood::Excited: eyes_.play(IdleAnim::Laugh); break;
    case Mood::Happy: eyes_.play(IdleAnim::Nod); break;
    case Mood::Love: eyes_.play(IdleAnim::Shy); break;
    case Mood::Surprised: eyes_.play(IdleAnim::Pop); break;
    case Mood::Angry: eyes_.play(IdleAnim::Shake); break;
    case Mood::Sus: eyes_.play(IdleAnim::EyeRoll); break;
    case Mood::Sleepy: eyes_.play(IdleAnim::Yawn); break;
    default: eyes_.play(IdleAnim::Wink); break;
  }
}

void Brain::setTempMood(Mood m, uint32_t ms) {
  tempMood_ = m;
  tempUntil_ = millis() + ms;
  if (m == Mood::Sus) eyes_.lookAt(-0.9f, 0.1f, ms);
}

void Brain::setClaude(const String &state, const String &project) {
  const uint32_t now = millis();
  if (state == "working") {
    if (claude_ != ClaudeState::Working) claudeSince_ = now;
    claude_ = ClaudeState::Working;
  } else if (state == "waiting") {
    if (claude_ != ClaudeState::Waiting) {
      claudeSince_ = now;
      eyes_.play(IdleAnim::Pop);
      eyes_.lookAt(0, 0.2f, 3000);
      eyes_.blink();
    }
    claude_ = ClaudeState::Waiting;
  } else if (state == "done") {
    if (claude_ == ClaudeState::Working) eyes_.play(IdleAnim::Nod);  // job done
    claude_ = ClaudeState::None;
    say("Claude finished! Go check it.", Mood::Happy, 5000);
  } else {
    claude_ = ClaudeState::None;
  }
  panel_.setClaude(claude_, project);
}

bool Brain::pomodoro(const String &action) {
  const uint32_t now = millis();
  if (action == "start") {
    pomo_ = PomoPhase::Focus;
    pomoTotal_ = g_settings.pomoFocus * 60000UL;
    pomoEnd_ = now + pomoTotal_;
    pomoRound_ = 1;
    say("Pomodoro on. Lock in!", Mood::Excited, 3500);
    pushEvent("pomo_start");
    return true;
  }
  if (action == "stop") {
    pomo_ = PomoPhase::Off;
    return true;
  }
  if (action == "skip" && pomo_ != PomoPhase::Off) {
    pomoEnd_ = now;  // tickPomodoro advances the phase
    return true;
  }
  return false;
}

uint32_t Brain::pomoFocusMs() const { return g_settings.pomoFocus * 60000UL; }

bool Brain::timer(const String &action, uint32_t seconds) {
  const uint32_t now = millis();
  if (action == "start") {
    if (seconds == 0) return false;
    timerTotal_ = min<uint32_t>(seconds, 6 * 3600) * 1000UL;
    timerEnd_ = now + timerTotal_;
    timerOn_ = true;
    timerPaused_ = false;
    timerDoneAt_ = 0;
    pushEvent("timer_start");
    return true;
  }
  if (action == "toggle" && timerOn_) return timer(timerPaused_ ? "resume" : "pause", 0);
  if (action == "pause" && timerOn_ && !timerPaused_) {
    timerLeft_ = timerRemainMs(now);
    timerPaused_ = true;
    return true;
  }
  if (action == "resume" && timerOn_ && timerPaused_) {
    timerEnd_ = now + timerLeft_;
    timerPaused_ = false;
    return true;
  }
  if ((action == "pause" || action == "resume") && timerOn_) return true;  // already in that state
  if (action == "add" && timerOn_) {
    if (timerPaused_) timerLeft_ += seconds * 1000UL;
    timerEnd_ += seconds * 1000UL;
    timerTotal_ += seconds * 1000UL;
    return true;
  }
  if (action == "stop") {
    timerOn_ = false;
    timerPaused_ = false;
    timerDoneAt_ = 0;
    return true;
  }
  return false;
}

bool Brain::stopwatch(const String &action) {
  const uint32_t now = millis();
  if (action == "start") {
    swOn_ = swRunning_ = true;
    swAcc_ = 0;
    swStart_ = now;
    return true;
  }
  if (action == "toggle") return stopwatch(!swOn_ ? "start" : swRunning_ ? "pause" : "resume");
  if (action == "pause") {
    if (swRunning_) swAcc_ += now - swStart_;
    swRunning_ = false;
    return swOn_;
  }
  if (action == "resume") {
    if (!swOn_) return stopwatch("start");
    if (!swRunning_) swStart_ = now;
    swRunning_ = true;
    return true;
  }
  if (action == "reset" || action == "stop") {
    swOn_ = swRunning_ = false;
    swAcc_ = 0;
    return true;
  }
  return false;
}

void Brain::tickTimer(uint32_t now) {
  if (!timerOn_ || timerPaused_ || static_cast<int32_t>(now - timerEnd_) < 0) return;
  timerOn_ = false;
  timerDoneAt_ = now ? now : 1;
  eyes_.play(IdleAnim::Pop);
  say("Time's up, " + g_settings.name + "!", Mood::Excited, 6000);
  pushEvent("timer_done");
}

void Brain::tickPomodoro(uint32_t now) {
  if (pomo_ == PomoPhase::Off) {
    panel_.setPomodoro(false, true, 0, 1, 0);
    return;
  }
  if (static_cast<int32_t>(now - pomoEnd_) >= 0) {
    if (pomo_ == PomoPhase::Focus) {
      pomo_ = PomoPhase::Break;
      pomoTotal_ = g_settings.pomoBreak * 60000UL;
      say("Pomodoro done! Break time, " + g_settings.name + ".", Mood::Love, 7000);
      pushEvent("pomo_break");
    } else {
      pomo_ = PomoPhase::Focus;
      pomoTotal_ = g_settings.pomoFocus * 60000UL;
      pomoRound_++;
      say("Break over. Let's go!", Mood::Excited, 5000);
      pushEvent("pomo_focus");
    }
    pomoEnd_ = now + pomoTotal_;
  }
  panel_.setPomodoro(true, pomo_ == PomoPhase::Focus, pomoEnd_ - now, pomoTotal_, pomoRound_);
}

void Brain::tickClaude(uint32_t now) {
  if (claude_ == ClaudeState::Working && now - claudeSince_ > kClaudeWorkingExpire) setClaude("none", "");
  if (claude_ == ClaudeState::Waiting && now - claudeSince_ > kClaudeWaitingExpire) setClaude("none", "");
  if (claude_ == ClaudeState::Working && now > nextThinkGlance_) {
    // "Thinking" glance up and to the side.
    eyes_.lookAt((esp_random() % 2) ? 0.7f : -0.7f, -0.75f, 1800);
    nextThinkGlance_ = now + urand(2500, 5000);
  }
}

bool Brain::showMusicView(uint32_t now) const {
  if (!music_.playing() || !music_.hasTrack()) return false;
  if (claude_ == ClaudeState::Waiting || pomo_ == PomoPhase::Focus) return false;
  const uint32_t t = now - music_.trackChangedAt();
  if (t < 25000) return true;                 // fresh track: show it off
  return ((t - 25000) % 60000) < 15000;       // then 15 s of every minute
}

const char *viewName(View v) {
  switch (v) {
    case View::Face: return "face";
    case View::Music: return "music";
    case View::Clock: return "clock";
    case View::Focus: return "focus";
    case View::Life: return "life";
    default: return "auto";
  }
}

constexpr uint32_t kPinMs = 120000;  // manual view sticks for 2 min

View Brain::topView(uint32_t now) const {
  if (pinned_ != View::Auto && static_cast<int32_t>(pinnedUntil_ - now) > 0) {
    if (pinned_ == View::Music && !music_.hasTrack()) return View::Face;
    return pinned_;
  }
  if (timerOn_ || timerDoneRecently(now) || swOn_ || pomo_ != PomoPhase::Off) return View::Focus;
  return showMusicView(now) ? View::Music : View::Face;
}

View Brain::cycleView(uint32_t now) {
  const View cur = topView(now);
  View next = cur == View::Face    ? View::Music
            : cur == View::Music ? View::Clock
            : cur == View::Clock ? View::Focus
            : cur == View::Focus ? View::Life
                                 : View::Face;
  if (next == View::Music && !music_.hasTrack()) next = View::Clock;
  pinned_ = next;
  pinnedUntil_ = now + kPinMs;
  return next;
}

bool Brain::setView(const String &name, uint32_t now) {
  View v;
  if (name == "face") v = View::Face;
  else if (name == "music") v = View::Music;
  else if (name == "clock") v = View::Clock;
  else if (name == "focus") v = View::Focus;
  else if (name == "life") v = View::Life;
  else if (name == "auto") v = View::Auto;
  else return false;
  pinned_ = v;
  pinnedUntil_ = now + kPinMs;
  return true;
}

Mood Brain::resolveMood(uint32_t now) {
  if (now < tempUntil_) return tempMood_;

  if (claude_ == ClaudeState::Waiting) return (now - claudeSince_ < 1500) ? Mood::Surprised : Mood::Happy;
  if (claude_ == ClaudeState::Working) return Mood::Focus;
  if (pomo_ == PomoPhase::Focus) return Mood::Focus;
  if (pomo_ == PomoPhase::Break) return Mood::Happy;

  const bool online = helperOnline(now);
  if (online && category_ == "away") return Mood::Sleepy;
  if (online && music_.playing()) return Mood::Music;
  if (online && hasSuggested_) return suggested_;

  if (!online) {
    struct tm tmv;
    if (getLocalTime(&tmv, 0) && tmv.tm_hour >= 1 && tmv.tm_hour < 6) return Mood::Sleepy;
  }

  if (g_settings.quirks) {
    if (now > nextQuirk_) {
      static const Mood quirks[] = {Mood::Happy, Mood::Love, Mood::Sus, Mood::Surprised, Mood::Excited};
      setTempMood(quirks[esp_random() % 5], 2600);
      nextQuirk_ = now + urand(35000, 80000);
      return tempMood_;
    }
    if (now > nextAnim_ && !eyes_.animating()) {
      static const IdleAnim anims[] = {IdleAnim::LookAround, IdleAnim::Curious, IdleAnim::Wiggle, IdleAnim::Yawn,
                                       IdleAnim::Peek,       IdleAnim::Wink,    IdleAnim::Shy,    IdleAnim::EyeRoll,
                                       IdleAnim::Dizzy,      IdleAnim::Laugh,   IdleAnim::Rainbow, IdleAnim::Starry,
                                       IdleAnim::Glitch};
      eyes_.play(anims[esp_random() % (sizeof(anims) / sizeof(anims[0]))]);
      nextAnim_ = now + urand(9000, 22000);
    }
  }
  return Mood::Idle;
}

void Brain::offlineHype(uint32_t now) {
  if (now < nextOfflineHype_) return;
  nextOfflineHype_ = now + urand(12, 20) * 60UL * 1000UL;
  char buf[64];
  snprintf(buf, sizeof(buf), kOfflineLines[esp_random() % kOfflineLineCount], g_settings.name.c_str());
  say(buf, Mood::Excited, 6000);
}

void Brain::update(uint32_t now) {
  const bool online = helperOnline(now);
  panel_.setHelperOnline(online);
  panel_.setShowLyrics(g_settings.lyrics);

  if (wasOnline_ && !online) {
    hasSuggested_ = false;
    category_ = "";
    music_.clear();
    panel_.setActivity("", "", 0);
  }
  wasOnline_ = online;

  if (!online) offlineHype(now);
  tickPomodoro(now);
  tickTimer(now);
  tickClaude(now);
  eyes_.setBrows(g_settings.brows);

  // Sing along: lip-sync when we have a lyric line, hum otherwise.
  uint8_t sing = 0;
  if (g_settings.sing && online && music_.playing() && claude_ != ClaudeState::Waiting &&
      pomo_ != PomoPhase::Focus && now >= tempUntil_) {
    sing = music_.lyricCur().length() ? 2 : 1;
  }
  eyes_.setSing(sing, music_.lyricChangedAt(), syllables(music_.lyricCur()), music_.lyricLineMs());
  eyes_.setMood(resolveMood(now));
}

void Brain::pushEvent(const char *ev) {
  if (eventCount_ < 8) events_[eventCount_++] = ev;
}

String Brain::takeEventsJson() {
  String s = "[";
  for (uint8_t i = 0; i < eventCount_; i++) {
    if (i) s += ",";
    s += "\"" + events_[i] + "\"";
  }
  s += "]";
  eventCount_ = 0;
  return s;
}

String Brain::statusJson(uint32_t now) const {
  static const char *claudeNames[] = {"none", "working", "waiting"};
  static const char *pomoNames[] = {"off", "focus", "break"};
  String s = "{\"ok\":true,\"mood\":\"";
  s += moodName(eyes_.mood());
  s += "\",\"companion\":";
  s += helperOnline(now) ? "true" : "false";
  s += ",\"claude\":\"";
  s += claudeNames[static_cast<uint8_t>(claude_)];
  s += "\",\"pomodoro\":{\"phase\":\"";
  s += pomoNames[static_cast<uint8_t>(pomo_)];
  s += "\",\"remaining_s\":";
  s += pomo_ == PomoPhase::Off ? 0 : (pomoEnd_ - now) / 1000;
  s += ",\"round\":";
  s += pomoRound_;
  s += "},\"music\":{\"playing\":";
  s += music_.playing() ? "true" : "false";
  s += ",\"track\":\"";
  String tr = music_.track();
  tr.replace("\\", "/");
  tr.replace("\"", "'");
  s += tr;
  s += "\"},\"heap\":";
  s += ESP.getFreeHeap();
  s += ",\"maxblk\":";
  s += (uint32_t)heap_caps_get_largest_free_block(MALLOC_CAP_8BIT);
  s += ",\"uptime_s\":";
  s += now / 1000;
  s += "}";
  return s;
}
