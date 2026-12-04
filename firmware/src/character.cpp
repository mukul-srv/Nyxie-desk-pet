#include "character.h"

#include <math.h>

Character characterFromPersona(const String &p) {
  if (p == "allmight") return Character::AllMight;
  if (p == "prime") return Character::Prime;
  if (p == "modi") return Character::Modi;
  return Character::None;
}

namespace {

uint16_t rgb(uint8_t r, uint8_t g, uint8_t b) {
  return ((r & 0xF8) << 8) | ((g & 0xFC) << 3) | (b >> 3);
}

// Blend toward black: cheap "alpha" on the black canvas.
uint16_t dim(uint8_t r, uint8_t g, uint8_t b, float a) {
  a = constrain(a, 0.0f, 1.0f);
  return rgb(r * a, g * a, b * a);
}

struct Pen {
  TFT_eSprite &s;
  float cx, cy, k;

  float X(float x) const { return cx + x * k; }
  float Y(float y) const { return cy + y * k; }

  void poly(std::initializer_list<float> pts, uint16_t col) { polyv(pts.begin(), pts.size() / 2, col); }
  // Scanline fill, works for concave outlines too.
  void polyv(const float *xy, int n, uint16_t col) {
    if (n > 40) n = 40;
    float xs[40], ys[40];
    for (int i = 0; i < n; i++) {
      xs[i] = X(xy[2 * i]);
      ys[i] = Y(xy[2 * i + 1]);
    }
    float ymin = 1e9, ymax = -1e9;
    for (int j = 0; j < n; j++) {
      ymin = min(ymin, ys[j]);
      ymax = max(ymax, ys[j]);
    }
    for (int y = (int)ceilf(ymin); y <= (int)floorf(ymax); y++) {
      const float sy = y + 0.5f;
      float hit[40];
      int m = 0;
      for (int j = 0; j < n; j++) {
        const int q = (j + 1) % n;
        const float y0 = ys[j], y1 = ys[q];
        if ((y0 <= sy && y1 > sy) || (y1 <= sy && y0 > sy)) hit[m++] = xs[j] + (sy - y0) * (xs[q] - xs[j]) / (y1 - y0);
      }
      for (int a = 1; a < m; a++)  // insertion sort
        for (int b = a; b > 0 && hit[b - 1] > hit[b]; b--) {
          const float t = hit[b];
          hit[b] = hit[b - 1];
          hit[b - 1] = t;
        }
      for (int a = 0; a + 1 < m; a += 2) {
        const int x0 = lroundf(hit[a]), x1 = lroundf(hit[a + 1]);
        if (x1 >= x0) s.drawFastHLine(x0, y, x1 - x0 + 1, col);
      }
    }
  }
  void oval(float x, float y, float rx, float ry, uint16_t col) {
    s.fillEllipse(lroundf(X(x)), lroundf(Y(y)), max(1L, lroundf(rx * k)), max(1L, lroundf(ry * k)), col);
  }
  void rrect(float x, float y, float w, float h, float r, uint16_t col) {
    const int W = lroundf(w * k), H = lroundf(h * k);
    if (W < 1 || H < 1) return;
    s.fillRoundRect(lroundf(X(x)), lroundf(Y(y)), W, H, min((int)lroundf(r * k), min(W, H) / 2), col);
  }
  void line(float x0, float y0, float x1, float y1, float w, uint16_t col) {
    s.drawWideLine(X(x0), Y(y0), X(x1), Y(y1), max(1.0f, w * k), col, TFT_BLACK);
  }
};

void allMight(Pen &p, const CharAnim &a) {
  const uint16_t gold = rgb(250, 200, 45), goldDk = rgb(212, 146, 20), skin = rgb(242, 198, 150),
                 skinDk = rgb(198, 140, 96), shadow = rgb(28, 28, 46), ink = rgb(30, 22, 20),
                 blue = rgb(38, 72, 175), red = rgb(205, 32, 48), white = rgb(250, 250, 250);
  const float wob = sinf(a.now / 85.0f) * 3.5f * min(1.0f, a.talk * 0.7f + a.joy * 0.6f);

  p.rrect(-56, 52, 112, 22, 10, blue);
  p.poly({-20, 52, 0, 68, 20, 52}, red);
  p.poly({-44, -34, -62, 6, -52, 36, -36, 4}, gold);
  p.poly({44, -34, 62, 6, 52, 36, 36, 4}, gold);
  p.oval(0, 2, 40, 42, skin);
  p.rrect(-37, 6, 74, 44, 15, skin);
  p.poly({-2, -36, -14, -40, -30 + wob, -70, -37 + wob, -82, -22 + wob, -66, -6, -46}, gold);
  p.poly({2, -36, 14, -40, 30 - wob, -70, 37 - wob, -82, 22 - wob, -66, 6, -46}, gold);
  p.oval(0, -32, 39, 15, gold);
  p.poly({-39, -34, -31, -14, -22, -30, -12, -16, 0, -30, 12, -16, 22, -30, 31, -14, 39, -34, 30, -44, -30, -44}, gold);
  p.line(-31, -15, -8, -9, 5, goldDk);
  p.line(31, -15, 8, -9, 5, goldDk);
  p.poly({-33, -12, -6, -6, 6, -6, 33, -12, 31, 4, -31, 4}, shadow);
  const float lx = a.lookX * 4, ph = max(0.6f, 3.6f * a.open);
  p.oval(-17 + lx, -3, 4.6f, ph, rgb(185, 228, 255));
  p.oval(17 + lx, -3, 4.6f, ph, rgb(185, 228, 255));
  p.line(-27, 8, -31, 24, 2.2f, skinDk);
  p.line(27, 8, 31, 24, 2.2f, skinDk);
  p.line(0, 0, 3, 11, 2, skinDk);
  const float open = a.mouth * 11, mx = -29, mw = 58, top = 16;
  p.rrect(mx - 1.5f, top - 1.5f, mw + 3, 15 + open + 3, 7, ink);
  p.rrect(mx, top, mw, 15 + open, 6, white);
  if (open > 1) p.rrect(mx + 3, top + 6.5f, mw - 6, open, 3, rgb(90, 20, 30));
  else p.line(mx + 2, top + 7.5f, mx + mw - 2, top + 7.5f, 1.4f, ink);
  for (int i = 1; i < 6; i++) {
    const float x = mx + i * mw / 6;
    p.line(x, top + 1, x, top + 6, 1.2f, ink);
    p.line(x, top + 9 + open, x, top + 14 + open, 1.2f, ink);
  }
  if (a.joy > 0.3f) {
    for (int i = 0; i < 8; i++) {
      const float ang = i * PI / 4 + a.now / 1800.0f;
      const float tw = 0.5f + 0.5f * sinf(a.now / 160.0f + i * 1.3f);
      const float r0 = 70, r1 = 70 + 10 * tw * a.joy;
      p.line(cosf(ang) * r0, sinf(ang) * r0 * 0.75f, cosf(ang) * r1, sinf(ang) * r1 * 0.75f, 2.4f, dim(255, 214, 60, a.joy));
    }
  }
}

void prime(Pen &p, const CharAnim &a) {
  const uint16_t blue = rgb(42, 84, 205), blueDk = rgb(24, 46, 132), silver = rgb(204, 210, 218),
                 silverDk = rgb(140, 148, 160), visor = rgb(14, 22, 48);
  const float glow = min(1.0f, 0.75f + 0.25f * sinf(a.now / 450.0f) + a.talk * 0.3f);
  p.rrect(-48, -74, 8, 48, 3, blue);
  p.rrect(40, -74, 8, 48, 3, blue);
  p.rrect(-48, -74, 8, 8, 3, rgb(110, 150, 240));
  p.rrect(40, -74, 8, 8, 3, rgb(110, 150, 240));
  p.rrect(-56, -24, 16, 50, 5, blueDk);
  p.rrect(40, -24, 16, 50, 5, blueDk);
  p.rrect(-42, -52, 84, 64, 20, blue);
  p.poly({-9, -10, -7, -50, 0, -58, 7, -50, 9, -10}, silver);
  p.line(0, -54, 0, -14, 1.6f, silverDk);
  p.poly({-37, -4, 37, -4, 31, 40, 12, 58, -12, 58, -31, 40}, silver);
  p.poly({-37, -4, -22, 4, -30, 36}, blueDk);
  p.poly({37, -4, 22, 4, 30, 36}, blueDk);
  p.rrect(-35, -16, 70, 15, 4, visor);
  const float eh = max(1.2f, 6.5f * a.open), lx = a.lookX * 3;
  const uint16_t eye = dim(80, 222, 255, glow);
  p.poly({-30 + lx, -12, -10 + lx, -10, -10 + lx, -10 + eh, -28 + lx, -12 + eh}, eye);
  p.poly({30 + lx, -12, 10 + lx, -10, 10 + lx, -10 + eh, 28 + lx, -12 + eh}, eye);
  p.rrect(-21, 8, 42, 36, 7, silverDk);
  const float xs[3] = {-11, 0, 11};
  for (float x : xs) {
    p.line(x, 13, x, 39, 3.2f, rgb(96, 104, 118));
    if (a.talk > 0.05f) p.line(x, 13, x, 39, 2, dim(90, 225, 255, max(0.25f, a.mouth * a.talk)));
  }
  p.rrect(-14, 46, 28, 6, 2, silverDk);
  if (a.talk > 0.1f) {
    const float t = fmodf(a.now / 700.0f, 1.0f);
    p.line(-33, -15 + t * 13, 33, -15 + t * 13, 1.4f, dim(170, 240, 255, a.talk));
  }
}

void modi(Pen &p, const CharAnim &a) {
  const uint16_t skin = rgb(214, 160, 120), skinDk = rgb(176, 124, 90), white = rgb(240, 240, 238),
                 whiteDk = rgb(206, 206, 204), frame = rgb(110, 90, 55), ink = rgb(45, 32, 26),
                 lips = rgb(168, 92, 82), saffron = rgb(255, 153, 51);
  p.cy += a.joy * 4 * max(0.0f, sinf(a.now / 900.0f)) * p.k;
  p.rrect(-54, 54, 108, 20, 9, saffron);
  p.poly({-14, 54, 0, 66, 14, 54}, white);
  p.oval(0, -30, 40, 22, white);
  p.oval(-36, -14, 10, 18, white);
  p.oval(36, -14, 10, 18, white);
  p.oval(-39, 2, 7, 11, skinDk);
  p.oval(39, 2, 7, 11, skinDk);
  p.oval(0, -2, 37, 45, skin);
  p.line(-16, -34, 16, -34, 1.3f, skinDk);
  p.line(-12, -29, 12, -29, 1.3f, skinDk);
  p.poly({-37, 0, -35, 28, -22, 48, 0, 56, 22, 48, 35, 28, 37, 0, 28, 16, 14, 24, 0, 26, -14, 24, -28, 16}, white);
  const float open = a.mouth * 7;
  if (open > 0.8f) p.oval(0, 30 + open / 2, 8, 1.5f + open / 2, rgb(70, 25, 25));
  else {
    p.line(-7, 29, 0, 31 + a.joy * 1.5f, 2.6f, lips);
    p.line(0, 31 + a.joy * 1.5f, 7, 29, 2.6f, lips);
  }
  p.oval(-7, 24, 10, 4.5f, white);
  p.oval(7, 24, 10, 4.5f, white);
  p.line(0, -4, 2.5f, 13, 2, skinDk);
  p.oval(0, 15, 6, 2.6f, skinDk);
  p.line(-25, -14, -7, -12, 4, whiteDk);
  p.line(25, -14, 7, -12, 4, whiteDk);
  const float lx = a.lookX * 2.5f, eh = max(0.6f, 2.8f * a.open);
  p.oval(-15 + lx, -4, 4.2f, eh, ink);
  p.oval(15 + lx, -4, 4.2f, eh, ink);
  for (int side = 0; side < 2; side++) {
    const float x0 = side == 0 ? -28 : 5;
    p.line(x0 + 2, -11, x0 + 21, -11, 1.4f, frame);
    p.line(x0 + 2, 4, x0 + 21, 4, 1.0f, frame);
    p.line(x0, -9, x0, 2, 1.0f, frame);
    p.line(x0 + 23, -9, x0 + 23, 2, 1.0f, frame);
  }
  p.line(-5, -7, 5, -7, 1.4f, frame);
  p.line(-28, -8, -37, -4, 1.4f, frame);
  p.line(28, -8, 37, -4, 1.4f, frame);
  if (a.joy > 0.3f) {
    const float pts[4][2] = {{-66, -40}, {66, -34}, {-60, 30}, {62, 26}};
    for (int i = 0; i < 4; i++) {
      const float sz = (2 + 5 * fabsf(sinf(a.now / 200.0f + i * 1.7f))) * a.joy;
      p.line(pts[i][0] - sz, pts[i][1], pts[i][0] + sz, pts[i][1], 2, saffron);
      p.line(pts[i][0], pts[i][1] - sz, pts[i][0], pts[i][1] + sz, 2, saffron);
    }
  }
}

}  // namespace

void drawCharacter(TFT_eSprite &s, Character c, int cx, int cy, float k, const CharAnim &a) {
  Pen p{s, (float)cx, (float)cy, k};
  switch (c) {
    case Character::AllMight: allMight(p, a); break;
    case Character::Prime: prime(p, a); break;
    case Character::Modi: modi(p, a); break;
    default: break;
  }
}

bool themedTint(Character c, uint16_t &eye) {
  if (c == Character::Prime) return eye = rgb(80, 222, 255), true;
  if (c == Character::AllMight) return eye = rgb(185, 228, 255), true;
  return false;
}

bool themedBrow(Character c, uint16_t &brow) {
  if (c == Character::AllMight) return brow = rgb(212, 146, 20), true;
  if (c == Character::Modi) return brow = rgb(214, 214, 212), true;
  return false;
}

float themedEyeScale(Character c) {
  if (c == Character::AllMight) return 0.72f;
  if (c == Character::Modi) return 0.88f;
  if (c == Character::Prime) return 0.92f;
  return 1.0f;
}

namespace {
// Curve sampler into a flat xy array (design units).
int curveInto(float *xy, int at, float x0, float x1, int n, float (*f)(float, float), float arg) {
  for (int i = 0; i <= n; i++) {
    const float x = x0 + (x1 - x0) * i / n;
    xy[2 * (at + i)] = x;
    xy[2 * (at + i) + 1] = f(x, arg);
  }
  return at + n + 1;
}
float q36(float x) { return 1.0f - (x / 36) * (x / 36); }
float grinTop(float x, float) { return 46 + 3 * q36(x); }
float grinBot(float x, float open) { return 47 + (13 + open) * q36(x); }
}  // namespace

// Painter order: back to front. (g = where the eyes were drawn last frame.)
void drawThemedBack(TFT_eSprite &s, Character c, const EyeGeo &g, float k, const CharAnim &a) {
  const float cx = (g.lx + g.rx) / 2.0f, cy = g.y;
  Pen p{s, cx, cy, k};
  if (c == Character::Prime) {
    const uint16_t blue = rgb(42, 84, 205), blueDk = rgb(24, 46, 132), silver = rgb(204, 210, 218), visor = rgb(12, 20, 44);
    p.rrect(-124, -66, 248, 112, 26, blue);  // helmet shell
    p.rrect(-128, -96, 10, 56, 3, blue);     // antennae
    p.rrect(118, -96, 10, 56, 3, blue);
    p.rrect(-128, -96, 10, 10, 3, rgb(110, 150, 240));
    p.rrect(118, -96, 10, 10, 3, rgb(110, 150, 240));
    p.rrect(-132, -42, 18, 80, 6, blueDk);   // ear panels
    p.rrect(114, -42, 18, 80, 6, blueDk);
    p.poly({-122, -46, -104, -68, 104, -68, 122, -46}, blue);
    const float vx0 = (g.lx - g.lw / 2 - cx) / k - 12, vx1 = (g.rx + g.rw / 2 - cx) / k + 12;
    const float vh = max(g.lh, g.rh) / k + 20;
    p.rrect(vx0, -vh / 2, vx1 - vx0, vh, 18, visor);  // visor the eyes sit in
    p.poly({-10, -48, 0, -86, 10, -48}, silver);
    p.rrect(-7, -48, 14, 62, 4, silver);
  } else if (c == Character::AllMight) {
    const uint16_t gold = rgb(250, 200, 45), skin = rgb(242, 198, 150), sock = rgb(26, 24, 42);
    const float wob = sinf(a.now / 85.0f) * 4.0f * min(1.0f, a.talk * 0.7f + a.joy * 0.6f);
    p.poly({-114, -62, 114, -62, 108, 0, 60, 44, 0, 78, -60, 44, -108, 0}, skin);  // inverted-triangle face
    p.poly({-108, -60, -134, -12, -120, 40, -98, -6}, gold);
    p.poly({108, -60, 134, -12, 120, 40, 98, -6}, gold);
    p.poly({-118, -52, -100, -42, -80, -56, -58, -46, -36, -58, -14, -48, 0, -58, 14, -48, 36, -58, 58, -46, 80, -56, 100, -42, 118, -52, 104, -70, -104, -70}, gold);
    p.poly({-4, -58, -20, -62, -46 + wob, -90, -58 + wob, -102, -36 + wob, -86, -10, -68}, gold);
    p.poly({4, -58, 20, -62, 46 - wob, -90, 58 - wob, -102, 36 - wob, -86, 10, -68}, gold);
    p.poly({-30, -56, 30, -56, 24, -38, -24, -38}, sock);
    // deep-set eyes: sockets hugging each eye (pixel space)
    Pen px{s, 0, 0, 1};
    const float ex[2] = {g.lx, g.rx}, ew[2] = {g.lw, g.rw}, eh[2] = {g.lh, g.rh};
    for (int i = 0; i < 2; i++) {
      const float w = ew[i] + 22 * k, h = eh[i] + 18 * k;
      px.rrect(ex[i] - w / 2, g.y - h / 2 - 4 * k, w, h, 26 * k, sock);
    }
  } else if (c == Character::Modi) {
    const uint16_t white = rgb(240, 240, 238);
    p.poly({-116, 0, -104, 46, -64, 72, 0, 84, 64, 72, 104, 46, 116, 0, 94, 34, 54, 54, 0, 60, -54, 54, -94, 34}, white);
    p.oval(-120, -12, 11, 32, white);
    p.oval(120, -12, 11, 32, white);
    p.oval(0, -64, 112, 20, white);
  }
}

void drawThemedFront(TFT_eSprite &s, Character c, const EyeGeo &g, float k, const CharAnim &a) {
  const float cx = (g.lx + g.rx) / 2.0f, cy = g.y;
  Pen p{s, cx, cy, k};
  if (c == Character::Prime) {
    const uint16_t silver = rgb(204, 210, 218), silverDk = rgb(140, 148, 160), blueDk = rgb(24, 46, 132);
    p.poly({-74, 46, 74, 46, 60, 78, -60, 78}, silver);
    p.poly({-74, 46, -60, 78, -82, 60}, blueDk);
    p.poly({74, 46, 60, 78, 82, 60}, blueDk);
    p.rrect(-36, 50, 72, 24, 6, silverDk);
    const float xs[3] = {-20, 0, 20};
    for (float x : xs) {
      p.line(x, 53, x, 71, 3.4f, rgb(96, 104, 118));
      if (a.talk > 0.05f) p.line(x, 53, x, 71, 2.2f, dim(90, 225, 255, max(0.3f, a.mouth * a.talk)));
    }
    const float period = a.talk > 0.1f ? 900.0f : 5000.0f;
    const float t = fmodf(a.now, period) / 900.0f;
    if (t < 1.0f) {
      const float x = -110 + 220 * t;
      p.line(x, -40, x + 10, 40, 3, dim(170, 240, 255, 0.6f * (1 - fabsf(2 * t - 1))));
    }
  } else if (c == Character::AllMight) {
    const uint16_t ink = rgb(30, 22, 20), crease = rgb(198, 140, 96);
    p.line(-50, 38, -42, 58, 2.4f, crease);
    p.line(50, 38, 42, 58, 2.4f, crease);
    const float open = a.mouth * 8;
    float xy[2 * 40];
    // outline
    int n = curveInto(xy, 0, -38.5f, 38.5f, 18, [](float x, float) { return grinTop(constrain(x, -36.0f, 36.0f), 0) - 2.5f; }, 0);
    n = curveInto(xy, n, 38.5f, -38.5f, 18, [](float x, float o) { return grinBot(constrain(x, -36.0f, 36.0f), o) + 2.5f; }, open);
    p.polyv(xy, n, ink);
    n = curveInto(xy, 0, -36, 36, 18, grinTop, 0);
    n = curveInto(xy, n, 36, -36, 18, grinBot, open);
    p.polyv(xy, n, rgb(250, 250, 250));
    if (open > 1) {
      n = curveInto(xy, 0, -30, 30, 14, [](float x, float) { return grinTop(x, 0) + 5.5f * q36(x); }, 0);
      n = curveInto(xy, n, 30, -30, 14, [](float x, float o) { return grinTop(x, 0) + (5.5f + o) * q36(x); }, open);
      p.polyv(xy, n, rgb(90, 20, 30));
    } else {
      for (int i = 0; i < 14; i++) {
        const float x0 = -34 + i * 68.0f / 14, x1 = x0 + 68.0f / 14;
        p.line(x0, grinTop(x0, 0) + 6 * q36(x0), x1, grinTop(x1, 0) + 6 * q36(x1), 1.3f, ink);
      }
    }
    for (int i = 1; i < 6; i++) {
      const float x = -36 + i * 12.0f;
      const float m = grinTop(x, 0) + 6 * q36(x);
      p.line(x, grinTop(x, 0) + 1, x, m - 0.5f, 1.2f, ink);
      p.line(x, m + open * q36(x) + 0.5f, x, grinBot(x, open) - 1, 1.2f, ink);
    }
    const float t = fmodf(a.now, 4200.0f) / 500.0f;
    if (t < 1.0f) {
      const float sz = 7 * (1 - fabsf(2 * t - 1));
      p.line(22 - sz, 50, 22 + sz, 50, 2, TFT_WHITE);
      p.line(22, 50 - sz, 22, 50 + sz, 2, TFT_WHITE);
    }
  } else if (c == Character::Modi) {
    const uint16_t frame = rgb(176, 140, 64);
    Pen px{s, 0, 0, 1};
    const float ex[2] = {g.lx, g.rx}, ew[2] = {g.lw, g.rw}, eh[2] = {g.lh, g.rh};
    for (int i = 0; i < 2; i++) {
      const int w = lroundf(ew[i] + 16 * k), h = lroundf(eh[i] * 0.78f + 10 * k);
      const int x0 = lroundf(ex[i] - w / 2.0f), y0 = lroundf(g.y - h / 2.0f + 4 * k);
      const int r = lroundf(12 * k);
      for (int d = 0; d < 3; d++) s.drawRoundRect(x0 + d, y0 + d, w - 2 * d, h - 2 * d, max(1, r - d), frame);
    }
    const float by = g.y - max(g.lh, g.rh) * 0.12f;
    px.line(g.lx + g.lw / 2 + 8 * k, by, g.rx - g.rw / 2 - 8 * k, by, 3 * k, frame);
    px.line(g.lx - g.lw / 2 - 8 * k, by, cx - 122 * k, by + 8 * k, 2.6f * k, frame);
    px.line(g.rx + g.rw / 2 + 8 * k, by, cx + 122 * k, by + 8 * k, 2.6f * k, frame);
    const float t = fmodf(a.now, 5200.0f) / 700.0f;
    if (t < 1.0f) {
      for (int i = 0; i < 2; i++) {
        const float x = ex[i] - ew[i] / 2 + ew[i] * t;
        px.line(x, g.y - 20 * k, x + 10 * k, g.y + 10 * k, 3 * k, TFT_WHITE);
      }
    }
    static const float half[9][2] = {{0, 46}, {-10, 45}, {-22, 48}, {-32, 55}, {-37, 63}, {-29, 60}, {-19, 57}, {-9, 56}, {0, 57}};
    for (int pass = 0; pass < 2; pass++) {
      const float grow = pass == 0 ? 1.12f : 1.0f;
      const uint16_t col = pass == 0 ? rgb(165, 165, 162) : rgb(244, 244, 242);
      for (int side = -1; side <= 1; side += 2) {
        float xy[18];
        for (int i = 0; i < 9; i++) {
          xy[2 * i] = half[i][0] * -side * grow;
          xy[2 * i + 1] = 54 + (half[i][1] - 54) * grow;
        }
        p.polyv(xy, 9, col);
      }
    }
    const uint16_t lips = rgb(168, 92, 82);
    if (a.mouth > 0.08f) {
      p.oval(0, 63 + a.mouth * 2, 10, 2 + a.mouth * 5.5f, rgb(70, 25, 25));
      p.line(-9, 61, 9, 61, 1.6f, lips);
    } else {
      for (int i = 0; i < 10; i++) {
        const float x0 = -11 + i * 2.2f, x1 = x0 + 2.2f;
        auto y = [&](float x) { return 61 + 2.5f * (1 - (x / 11) * (x / 11)) + a.joy; };
        p.line(x0, y(x0), x1, y(x1), 2.6f, lips);
      }
    }
  }
}

CharAnim CharFace::anim(Mood mood, uint32_t now) {
  const float dt = last_ ? min(100.0f, (float)(now - last_)) : 16.0f;
  last_ = now;
  talk_ += ((talkOn_ ? 1.0f : 0.0f) - talk_) * min(1.0f, dt / 90.0f);
  const float joy = (mood == Mood::Happy || mood == Mood::Excited || mood == Mood::Love) ? 1.0f : (mood == Mood::Music ? 0.5f : 0.0f);
  const float flap = (0.5f + 0.5f * sinf(now / 85.0f)) * (0.55f + 0.45f * fabsf(sinf(now / 230.0f)));
  return CharAnim{now, 1.0f, 0.0f, talk_ * flap, talk_, joy};
}

void CharFace::draw(TFT_eSprite &s, Character c, int cx, int cy, float k, Mood mood, uint32_t now) {
  const float dt = last_ ? min(100.0f, (float)(now - last_)) : 16.0f;
  last_ = now;
  talk_ += ((talkOn_ ? 1.0f : 0.0f) - talk_) * min(1.0f, dt / 90.0f);
  // Blink every 2.5-5.5 s, 140 ms.
  if (now >= nextBlink_) {
    blinkAt_ = now;
    nextBlink_ = now + 2500 + (esp_random() % 3000);
  }
  float open = 1.0f;
  if (blinkAt_ && now - blinkAt_ < 140) open = fabsf((now - blinkAt_) / 70.0f - 1.0f);
  if (mood == Mood::Sleepy) open *= 0.35f;
  const float joy = (mood == Mood::Happy || mood == Mood::Excited || mood == Mood::Love) ? 1.0f : (mood == Mood::Music ? 0.5f : 0.0f);
  const float flap = (0.5f + 0.5f * sinf(now / 85.0f)) * (0.55f + 0.45f * fabsf(sinf(now / 230.0f)));
  const float breathe = sinf(now / 1500.0f) * 2.0f;
  CharAnim a{now, open, sinf(now / 3100.0f) * 0.6f, talk_ * flap, talk_, joy};
  drawCharacter(s, c, cx, cy + (int)breathe, k, a);
}
