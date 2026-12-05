#pragma once

#include <TFT_eSPI.h>

#include "mood.h"

// Where the eyes were drawn (pixels, un-blinked height) - themed faces build around this.
struct EyeGeo {
  float lx = 160, rx = 160, y = 84, lw = 78, lh = 92, rw = 78, rh = 92;
};

// What the eyes are expressing right now (idle animation + mood), for character faces
// that draw their own eyes: they bob, squint, look and sparkle the same way.
struct EyeExpr {
  float dy = 0;        // vertical bounce, design units (nod / laugh)
  float happy = 0;     // 0..1 squint-smile
  float scale = 1;     // pop / shy
  float lookX = 0, lookY = 0;
  float lid = 0;       // 0..1 eyelids down (sleepy / eye roll / cry)
  float wink = 0;      // 0..1 right eye closed
  float hearts = 0, sparkles = 0, stars = 0, tears = 0;
};

// Short expressive animations played while idle.
enum class IdleAnim : uint8_t { None, LookAround, Curious, Wiggle, Yawn, Peek,
                                Nod, Shake, Wink, Laugh, Dizzy, Shy, Pop, EyeRoll, Rainbow, Glitch, Cry, Starry };

// "nod" -> IdleAnim::Nod etc. Returns None for unknown names.
IdleAnim animFromName(const String &n);

// Procedural Tabbie-style eyes (+ brows). Pure state + drawing: the caller owns
// the sprite, so the same face can be drawn full-size or small (music view).
class Eyes {
 public:
  Eyes();

  void setMood(Mood m);
  Mood mood() const { return mood_; }
  void setBaseColor(uint16_t c);
  // Themed faces: fixed eye / brow colour (animations' colours still win).
  void setTint(bool eyeOn, uint16_t eye, bool browOn, uint16_t brow) {
    tintOn_ = eyeOn, tint_ = eye, browTintOn_ = browOn, browTint_ = brow;
  }
  // Themed faces shrink the eyes (not the gap) so the face around them shows.
  void setEyeScale(float s) { eyeScale_ = s; }
  const EyeGeo &geo() const { return geo_; }
  // Mouth off: a themed face draws its own (grin / faceplate / moustache).
  void setMouth(bool on) { mouthOn_ = on; }
  void setBrows(bool on) { browsEnabled_ = on; }

  void blink();
  void lookAt(float x, float y, uint32_t holdMs);  // -1..1
  void openFromClosed();
  void play(IdleAnim a);
  // Sing-along: mode 0 off, 1 hum, 2 sing (lip-sync to the current lyric line).
  void setSing(uint8_t mode, uint32_t lineStart, uint16_t syllables, uint32_t lineMs);
  bool singing() const { return singMode_ > 0; }
  bool animating() const { return anim_ != IdleAnim::None; }

  void update(uint32_t now);
  // Draws the face centred on (cx, cy) into `s` (does not clear it).
  void draw(TFT_eSprite &s, int cx, int cy, float scale);
  EyeExpr expr() const;

 private:
  struct Shape {
    float w, h, r;
    float slant;    // +: inner corner lowered (angry), -: outer lowered (sad)
    float lid;      // 0..1 covered from top
    float happy;    // 0..1 bottom arch cut
    float yOff;
    float browY;    // brow gap above eye top
    float browAng;  // degrees, + = inner end down
  };
  struct Target {
    Shape l, r;
    uint16_t color;
    float gap, bounce, hearts, sparkles, zzz, brows;
    float saccadeRate, blinkRate;
  };
  struct Mods {  // idle animation modifiers
    float dyL, dyR, browL, browR, lid, hScale, happy, scale, winkR;
    float dx;        // whole-face x jitter (glitch)
    bool hasCol;     // colour override (rainbow / glitch / starry)
    uint16_t col;
    float tears;     // 0..1 crying
    float stars;     // 0..1 star-shaped eyes
  };

  Target targetFor(Mood m) const;
  void drawEye(TFT_eSprite &s, int cx, int cy, const Shape &e, float scale, bool isLeft, uint16_t col);
  void drawBrow(TFT_eSprite &s, int cx, int eyeTop, const Shape &e, float scale, bool isLeft, float lift,
                uint16_t col);
  void drawHeart(TFT_eSprite &s, int cx, int cy, float size, uint16_t col);
  void drawSparkles(TFT_eSprite &s, int cx, int cy, float scale);
  void drawZzz(TFT_eSprite &s, int x, int y);
  void drawStar(TFT_eSprite &s, int cx, int cy, float r, float rot, uint16_t col);
  void drawTears(TFT_eSprite &s, int cx, int eyeY, float scale);
  void drawMouth(TFT_eSprite &s, int cx, int y, float scale, uint16_t col);
  void drawIdleMouth(TFT_eSprite &s, int cx, int y, float scale, uint16_t col);
  void drawNotes(TFT_eSprite &s, int cx, int cy, float scale, uint16_t col);
  float mouthTarget(uint32_t now) const;
  float blinkFactor(uint32_t now);
  void updateAnim(uint32_t now);

  bool tintOn_ = false, browTintOn_ = false, mouthOn_ = true;
  float eyeScale_ = 1.0f;
  EyeGeo geo_;
  uint16_t tint_ = 0, browTint_ = 0;
  Mood mood_ = Mood::Idle;
  uint16_t baseColor_;
  bool browsEnabled_ = true;
  Target tgt_;
  Shape curL_, curR_;
  float curGap_, curBounce_, curHearts_, curSparkles_, curZzz_, curBrows_;
  float colR_, colG_, colB_;
  Mods mods_{0, 0, 0, 0, 0, 1, 0, 1};

  float lookX_ = 0, lookY_ = 0, lookTX_ = 0, lookTY_ = 0;
  uint32_t nextSaccade_ = 0, lookHoldUntil_ = 0;

  uint32_t nextBlink_ = 0, blinkStart_ = 0;
  bool blinking_ = false, doubleBlink_ = false;

  IdleAnim anim_ = IdleAnim::None;
  uint32_t animStart_ = 0;
  bool animBlinked_ = false;

  uint8_t singMode_ = 0;
  uint32_t lineStart_ = 0, lineMs_ = 0;
  uint16_t syllables_ = 0;
  float singAmt_ = 0, mouthOpen_ = 0;
  float smile_ = 0.55f, oMouth_ = 0;  // resting mouth: smile (-1..1) / "o" (0..1)

  float bootOpen_ = 1.0f;
  uint32_t now_ = 0;
};
