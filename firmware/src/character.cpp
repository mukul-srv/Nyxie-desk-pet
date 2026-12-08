#include "character.h"

// The optional ESP32 display stays on its generic animated eyes until a
// dedicated Nyxie sprite rig is implemented. Legacy character renderers were
// removed so this personal build cannot accidentally expose unrelated faces.
Character characterFromPersona(const String &) { return Character::None; }

void drawCharacter(TFT_eSprite &, Character, int, int, float, const CharAnim &) {}

void drawThemedBack(TFT_eSprite &, Character, const EyeGeo &, float, const CharAnim &) {}

void drawThemedFront(TFT_eSprite &, Character, const EyeGeo &, float, const CharAnim &) {}

bool themedTint(Character, uint16_t &) { return false; }

bool themedBrow(Character, uint16_t &) { return false; }

float themedEyeScale(Character) { return 1.0f; }

void CharFace::draw(TFT_eSprite &, Character, int, int, float, Mood, uint32_t,
                    const EyeExpr &) {}

CharAnim CharFace::anim(Mood, uint32_t) { return {}; }
