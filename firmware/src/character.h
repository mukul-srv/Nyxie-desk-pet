#pragma once

// Optional ESP32 display hooks. The Nyxie build keeps its generic animated eyes
// until a dedicated Nyxie sprite rig is available; unrelated persona faces are removed.

#include <Arduino.h>
#include <TFT_eSPI.h>

#include "eyes.h"
#include "mood.h"

enum class Character : uint8_t { None };

Character characterFromPersona(const String &p);

struct CharAnim {
  uint32_t now;
  float open;    // 1 eyes open .. 0 closed
  float lookX;   // -1..1
  float mouth;   // 0..1 mouth open now
  float talk;    // 0..1 talking amount
  float joy;     // 0..1 happy / excited
  // From the eyes' idle animations (EyeExpr), so character faces react like the eyes do.
  float happy;     // squint-smile eyes (members left out of {...} are 0)
  float wink;      // right eye closed
  float hearts, sparkles, stars, tears;
};

void drawCharacter(TFT_eSprite &s, Character c, int cx, int cy, float k, const CharAnim &a);

// Themed eyes: original eyes + the character's features built around where the eyes are.
void drawThemedBack(TFT_eSprite &s, Character c, const EyeGeo &g, float k, const CharAnim &a);
void drawThemedFront(TFT_eSprite &s, Character c, const EyeGeo &g, float k, const CharAnim &a);
bool themedTint(Character c, uint16_t &eye);
bool themedBrow(Character c, uint16_t &brow);
float themedEyeScale(Character c);

// Owns blink / gaze / talk timing for the character face.
class CharFace {
 public:
  void setTalking(bool on) { talkOn_ = on; }
  void draw(TFT_eSprite &s, Character c, int cx, int cy, float k, Mood mood, uint32_t now, const EyeExpr &ex);
  // Animation state only (blink/talk/joy) for themed accessories.
  CharAnim anim(Mood mood, uint32_t now);

 private:
  bool talkOn_ = false;
  float talk_ = 0;
  uint32_t last_ = 0;
  uint32_t nextBlink_ = 2500;
  uint32_t blinkAt_ = 0;
};
