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
  // under = paint only where the canvas is still black (like the notch's DestinationOver):
  // drawn AFTER the eyes, so lid / happy cut-outs show the face behind instead of black holes.
  // Order is then front-to-back: the first fill ends up nearest.
  bool under;  // left out of {...} = false

  void span(int y, int x0, int x1, uint16_t col) {
    if (!under) {
      if (x1 >= x0) s.drawFastHLine(x0, y, x1 - x0 + 1, col);
      return;
    }
    const int W = s.width();
    if (y < 0 || y >= s.height()) return;
    x0 = max(x0, 0);
    x1 = min(x1, W - 1);
    if (s.getColorDepth() == 16) {
      uint16_t *row = static_cast<uint16_t *>(s.getPointer()) + y * W;
      const uint16_t c = (col >> 8) | (col << 8);  // sprite buffer is byte-swapped
      for (int x = x0; x <= x1; x++)
        if (row[x] == 0) row[x] = c;
    } else if (s.getColorDepth() == 8) {
      uint8_t *row = static_cast<uint8_t *>(s.getPointer()) + y * W;
      const uint8_t c = ((col & 0xE000) >> 8) | ((col & 0x0700) >> 6) | ((col & 0x0018) >> 3);
      for (int x = x0; x <= x1; x++)
        if (row[x] == 0) row[x] = c;
    }
  }

  float X(float x) const { return cx + x * k; }
  float Y(float y) const { return cy + y * k; }

  void poly(std::initializer_list<float> pts, uint16_t col) { polyv(pts.begin(), pts.size() / 2, col); }
  // Scanline fill, works for concave outlines too.
  void polyv(const float *xy, int n, uint16_t col) {
    if (n > 96) n = 96;
    float xs[96], ys[96];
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
      float hit[96];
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
        span(y, x0, x1, col);
      }
    }
  }
  void oval(float x, float y, float rx, float ry, uint16_t col) {
    if (!under) {
      s.fillEllipse(lroundf(X(x)), lroundf(Y(y)), max(1L, lroundf(rx * k)), max(1L, lroundf(ry * k)), col);
      return;
    }
    const float ox = X(x), oy = Y(y), RX = max(1.0f, rx * k), RY = max(1.0f, ry * k);
    for (int yy = (int)ceilf(oy - RY); yy <= (int)floorf(oy + RY); yy++) {
      const float d = (yy - oy) / RY, hw = RX * sqrtf(max(0.0f, 1 - d * d));
      span(yy, lroundf(ox - hw), lroundf(ox + hw), col);
    }
  }
  void rrect(float x, float y, float w, float h, float r, uint16_t col) {
    const int W = lroundf(w * k), H = lroundf(h * k);
    if (W < 1 || H < 1) return;
    const int R = min((int)lroundf(r * k), min(W, H) / 2), X0 = lroundf(X(x)), Y0 = lroundf(Y(y));
    if (!under) {
      s.fillRoundRect(X0, Y0, W, H, R, col);
      return;
    }
    for (int j = 0; j < H; j++) {
      float in = 0;
      const float dy = j < R ? R - j - 0.5f : (j >= H - R ? j - (H - R) + 0.5f : 0);
      if (dy > 0) in = R - sqrtf(max(0.0f, (float)R * R - dy * dy));
      span(Y0 + j, X0 + lroundf(in), X0 + W - 1 - lroundf(in), col);
    }
  }
  void line(float x0, float y0, float x1, float y1, float w, uint16_t col) {
    s.drawWideLine(X(x0), Y(y0), X(x1), Y(y1), max(1.0f, w * k), col, TFT_BLACK);
  }
  // Smooth closed shape through the points (Catmull-Rom, 4 samples per segment).
  void blob(const float *pts, int n, uint16_t col) {
    float xy[2 * 96];
    int m = 0;
    for (int i = 0; i < n && m < 93; i++) {
      const float *p0 = pts + 2 * ((i + n - 1) % n), *p1 = pts + 2 * i, *p2 = pts + 2 * ((i + 1) % n), *p3 = pts + 2 * ((i + 2) % n);
      for (int t4 = 0; t4 < 4; t4++) {
        const float t = t4 / 4.0f, t2 = t * t, t3 = t2 * t;
        for (int d = 0; d < 2; d++)
          xy[2 * m + d] = 0.5f * (2 * p1[d] + (-p0[d] + p2[d]) * t + (2 * p0[d] - 5 * p1[d] + 4 * p2[d] - p3[d]) * t2 +
                                  (-p0[d] + 3 * p1[d] - 3 * p2[d] + p3[d]) * t3);
        m++;
      }
    }
    polyv(xy, m, col);
  }
  // Smooth open stroke through the points.
  void curve(const float *pts, int n, float w, uint16_t col) {
    float px = pts[0], py = pts[1];
    for (int i = 0; i + 1 < n; i++) {
      const float *p0 = pts + 2 * max(0, i - 1), *p1 = pts + 2 * i, *p2 = pts + 2 * (i + 1), *p3 = pts + 2 * min(n - 1, i + 2);
      for (int t4 = 1; t4 <= 4; t4++) {
        const float t = t4 / 4.0f, t2 = t * t, t3 = t2 * t;
        float q[2];
        for (int d = 0; d < 2; d++)
          q[d] = 0.5f * (2 * p1[d] + (-p0[d] + p2[d]) * t + (2 * p0[d] - 5 * p1[d] + 4 * p2[d] - p3[d]) * t2 +
                         (-p0[d] + 3 * p1[d] - 3 * p2[d] + p3[d]) * t3);
        line(px, py, q[0], q[1], w, col);
        px = q[0];
        py = q[1];
      }
    }
  }
};

// A character's two small eyes: wink closes the right one; happy turns them into ^ ^ arcs.
void eyePair(Pen &p, float xl, float xr, float y, float rx, float ry, uint16_t col, const CharAnim &a) {
  for (int i = 0; i < 2; i++) {
    const float x = i ? xr : xl;
    const float open = i ? 1 - a.wink : 1.0f;
    if (open < 0.35f) {
      p.line(x - rx, y + 0.5f, x + rx, y + 0.5f, 1.6f, col);  // closed: a line
    } else if (a.happy > 0.4f) {
      p.line(x - rx, y + 1.5f, x, y - 2.0f, 1.8f, col);
      p.line(x, y - 2.0f, x + rx, y + 1.5f, 1.8f, col);
    } else {
      p.oval(x, y, rx, max(0.6f, ry * open), col);
    }
  }
}

void heartAt(Pen &p, float x, float y, float sz, uint16_t col) {
  p.oval(x - sz * 0.5f, y - sz * 0.25f, sz * 0.55f, sz * 0.55f, col);
  p.oval(x + sz * 0.5f, y - sz * 0.25f, sz * 0.55f, sz * 0.55f, col);
  p.poly({x - sz * 1.05f, y, x + sz * 1.05f, y, x, y + sz * 1.2f}, col);
}

void starAt(Pen &p, float x, float y, float r, float rot, uint16_t col) {
  float xy[20];
  for (int i = 0; i < 10; i++) {
    const float ang = rot + i * PI / 5 - PI / 2, rr = (i % 2) ? r * 0.45f : r;
    xy[2 * i] = x + cosf(ang) * rr;
    xy[2 * i + 1] = y + sinf(ang) * rr;
  }
  p.polyv(xy, 10, col);
}

// Effects every character shares, driven by the eyes' animations: floating hearts (love),
// twinkles (sparkle / laugh), star-struck, tears. (ey = eye height, ex = eye x offset.)
void extras(Pen &p, const CharAnim &a, float ex, float ey) {
  if (a.hearts > 0.3f) {
    for (int i = 0; i < 3; i++) {
      const float ph = fmodf(a.now / 1600.0f + i / 3.0f, 1.0f);
      const float x = (i == 1 ? 1 : -1) * (58 + 8 * sinf(ph * 6 + i)), y = 30 - ph * 90;
      heartAt(p, x, y, (4 + 2 * sinf(a.now / 170.0f)) * a.hearts * (1 - ph * 0.5f), rgb(255, 80, 130));
    }
  }
  if (a.sparkles > 0.1f || a.stars > 0.3f) {
    const float amt = max(a.sparkles, a.stars);
    static const float pos[4][2] = {{-74, -46}, {76, -38}, {-68, 34}, {72, 30}};
    for (int i = 0; i < 4; i++) {
      const float sz = (2 + 5 * fabsf(sinf(a.now / 210.0f + i * 1.7f))) * amt;
      p.line(pos[i][0] - sz, pos[i][1], pos[i][0] + sz, pos[i][1], 1.8f, rgb(255, 214, 60));
      p.line(pos[i][0], pos[i][1] - sz, pos[i][0], pos[i][1] + sz, 1.8f, rgb(255, 214, 60));
    }
  }
  if (a.stars > 0.3f) {
    const float r = 7 * a.stars, rot = a.now / 300.0f;
    starAt(p, -ex, ey, r, rot, rgb(255, 214, 60));
    starAt(p, ex, ey, r, -rot, rgb(255, 214, 60));
  }
  if (a.tears > 0.1f) {
    for (int side = -1; side <= 1; side += 2) {
      const float ph = fmodf(a.now / 650.0f + (side > 0 ? 0.5f : 0), 1.0f);
      const float x = side * ex, y = ey + 6 + ph * 30, r = 2.2f * a.tears;
      p.oval(x, y, r, r, rgb(90, 170, 255));
      p.poly({x - r, y, x + r, y, x, y - 2.4f * r}, rgb(90, 170, 255));
    }
  }
}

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
  eyePair(p, -17 + lx, 17 + lx, -3, 4.6f, ph, rgb(185, 228, 255), a);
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
  const float lx = a.lookX * 3;
  const uint16_t eye = dim(80, 222, 255, min(1.0f, glow + a.joy * 0.25f));
  const float smile = max(a.happy, a.joy * 0.6f);
  for (int side = -1; side <= 1; side += 2) {
    const float open = a.open * (side > 0 ? 1 - a.wink : 1);
    const float eh = max(1.2f, 6.5f * open * (1 - 0.55f * smile));
    if (smile > 0.35f && open > 0.3f) {
      // happy optics: the slit bends into an arc (^ ^)
      const float x0 = side * 30.0f + lx, x1 = side * 10.0f + lx, xm = (x0 + x1) / 2;
      p.poly({x0, -6, xm, -13, x1, -6, x1, -6 + eh * 0.7f, xm, -13 + eh * 0.9f, x0, -6 + eh * 0.7f}, eye);
    } else {
      p.poly({side * 30.0f + lx, -12, side * 10.0f + lx, -10, side * 10.0f + lx, -10 + eh, side * 28.0f + lx, -12 + eh}, eye);
    }
  }
  p.rrect(-21, 8, 42, 36, 7, silverDk);
  const float xs[3] = {-11, 0, 11};
  for (float x : xs) {
    p.line(x, 13, x, 39, 3.2f, rgb(96, 104, 118));
    if (a.talk > 0.05f) p.line(x, 13, x, 39, 2, dim(90, 225, 255, max(0.25f, a.mouth * a.talk)));
  }
  p.rrect(-14, 46, 28, 6, 2, silverDk);
  if (a.joy > 0.3f) {  // energy ring: Prime's version of a laugh
    for (int i = 0; i < 10; i++) {
      const float ang = i * PI / 5 + a.now / 1400.0f;
      const float tw = 0.5f + 0.5f * sinf(a.now / 150.0f + i * 1.1f);
      const float r0 = 66, r1 = 66 + 9 * tw * a.joy;
      p.line(cosf(ang) * r0, sinf(ang) * r0 * 0.8f, cosf(ang) * r1, sinf(ang) * r1 * 0.8f, 2.2f, dim(90, 225, 255, a.joy));
    }
  }
  if (a.talk > 0.1f) {
    const float t = fmodf(a.now / 700.0f, 1.0f);
    p.line(-33, -15 + t * 13, 33, -15 + t * 13, 1.4f, dim(170, 240, 255, a.talk));
  }
}

void modi(Pen &p, const CharAnim &a) {
  const uint16_t skin = rgb(214, 160, 120), skinDk = rgb(176, 124, 90), white = rgb(240, 240, 238),
                 whiteDk = rgb(206, 206, 204), frame = rgb(255, 126, 20), ink = rgb(45, 32, 26),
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
  eyePair(p, -15 + lx, 15 + lx, -4, 4.2f, eh, ink, a);
  for (int side = 0; side < 2; side++) {
    const float x0 = side == 0 ? -28 : 5;
    p.line(x0 + 2, -11, x0 + 21, -11, 2.2f, frame);
    p.line(x0 + 2, 4, x0 + 21, 4, 1.4f, frame);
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
    case Character::AllMight: allMight(p, a); extras(p, a, 17, -3); break;
    case Character::Prime: prime(p, a); extras(p, a, 20, -9); break;
    case Character::Modi: modi(p, a); extras(p, a, 15, -4); break;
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

// --- Modi themed hair (design units around the eyes; mirrors chars.rs modi_hair) ---
float modiSway(const CharAnim &a) { return sinf(a.now / 1900.0f) * 1.2f; }
// Below the mouth the robot squashes the beard so the chin stays on the 150 px canvas.
float beardY(float y) { return y > 60 ? 60 + (y - 60) * 0.75f : y; }
int modiCap(float *xy) {
  static const float half[9][2] = {{0, -96}, {52, -94}, {94, -82}, {120, -60}, {128, -36}, {116, -42}, {92, -60}, {50, -71}, {0, -73}};
  int n = 0;
  for (int i = 0; i < 9; i++, n++) xy[2 * n] = half[i][0], xy[2 * n + 1] = half[i][1];
  for (int i = 7; i >= 1; i--, n++) xy[2 * n] = -half[i][0], xy[2 * n + 1] = half[i][1];
  return n;
}
int modiBeard(float *xy, float jaw) {
  const float outer[5][2] = {{130, -6}, {127, 24}, {114, 52}, {88, 76}, {48, 92 + jaw * 0.6f}};
  const float inner[5][2] = {{118, -6}, {117, 18}, {107, 38}, {86, 52}, {50, 61}};
  int n = 0;
  auto put = [&](float x, float y) { xy[2 * n] = x, xy[2 * n + 1] = beardY(y), n++; };
  for (int i = 0; i < 5; i++) put(outer[i][0], outer[i][1]);
  put(0, 99 + jaw);
  for (int i = 4; i >= 0; i--) put(-outer[i][0], outer[i][1]);
  for (int i = 0; i < 5; i++) put(-inner[i][0], inner[i][1]);
  put(0, 70 + jaw);
  for (int i = 4; i >= 0; i--) put(inner[i][0], inner[i][1]);
  return n;
}

// Drawn AFTER the eyes, filling only what is still black (front-to-back order).
void drawThemedBack(TFT_eSprite &s, Character c, const EyeGeo &g, float k, const CharAnim &a) {
  const float cx = (g.lx + g.rx) / 2.0f, cy = g.y;
  Pen p{s, cx, cy, k, true};
  if (c == Character::Prime) {
    const uint16_t blue = rgb(42, 84, 205), blueDk = rgb(24, 46, 132), silver = rgb(204, 210, 218), visor = rgb(12, 20, 44);
    p.rrect(-7, -48, 14, 62, 4, silver);  // nose ridge between the eyes
    p.poly({-10, -48, 0, -86, 10, -48}, silver);  // crest
    const float vx0 = (g.lx - g.lw / 2 - cx) / k - 12, vx1 = (g.rx + g.rw / 2 - cx) / k + 12;
    const float vh = max(g.lh, g.rh) / k + 20;
    p.rrect(vx0, -vh / 2, vx1 - vx0, vh, 18, visor);  // visor the eyes sit in
    p.poly({-122, -46, -104, -68, 104, -68, 122, -46}, blue);  // brow plate
    p.rrect(-132, -42, 18, 80, 6, blueDk);  // ear panels
    p.rrect(114, -42, 18, 80, 6, blueDk);
    p.rrect(-128, -96, 10, 10, 3, rgb(110, 150, 240));
    p.rrect(118, -96, 10, 10, 3, rgb(110, 150, 240));
    p.rrect(-128, -96, 10, 56, 3, blue);  // antennae
    p.rrect(118, -96, 10, 56, 3, blue);
    p.rrect(-124, -66, 248, 112, 26, blue);  // helmet shell, behind everything
  } else if (c == Character::AllMight) {
    const uint16_t gold = rgb(250, 200, 45), skin = rgb(242, 198, 150), sock = rgb(26, 24, 42);
    const float wob = sinf(a.now / 85.0f) * 4.0f * min(1.0f, a.talk * 0.7f + a.joy * 0.6f);
    // deep-set eyes: sockets hugging each eye (pixel space)
    Pen px{s, 0, 0, 1, true};
    const float ex[2] = {g.lx, g.rx}, ew[2] = {g.lw, g.rw}, eh[2] = {g.lh, g.rh};
    for (int i = 0; i < 2; i++) {
      const float w = ew[i] + 22 * k, h = eh[i] + 18 * k;
      px.rrect(ex[i] - w / 2, g.y - h / 2 - 4 * k, w, h, 26 * k, sock);
    }
    p.poly({-30, -56, 30, -56, 24, -38, -24, -38}, sock);
    p.poly({-4, -58, -20, -62, -46 + wob, -90, -58 + wob, -102, -36 + wob, -86, -10, -68}, gold);
    p.poly({4, -58, 20, -62, 46 - wob, -90, 58 - wob, -102, 36 - wob, -86, 10, -68}, gold);
    p.poly({-118, -52, -100, -42, -80, -56, -58, -46, -36, -58, -14, -48, 0, -58, 14, -48, 36, -58, 58, -46, 80, -56, 100, -42, 118, -52, 104, -70, -104, -70}, gold);
    p.poly({-108, -60, -134, -12, -120, 40, -98, -6}, gold);
    p.poly({108, -60, 134, -12, 120, 40, 98, -6}, gold);
    p.poly({-114, -62, 114, -62, 108, 0, 60, 44, 0, 78, -60, 44, -108, 0}, skin);  // inverted-triangle face
  } else if (c == Character::Modi) {
    // Swept-back hair cap, sideburns into a trimmed beard, ears between (same design as chars.rs).
    // The beard is squashed a little below the mouth so the chin fits the 150 px canvas.
    p.cx += modiSway(a) * k;
    const float jaw = a.mouth * 7;
    float cap[18 * 2], beard[22 * 2], g1[22 * 2];
    const int nc = modiCap(cap), nb = modiBeard(beard, jaw);
    const uint16_t white = rgb(244, 243, 240), rim = rgb(140, 140, 138), ear = rgb(196, 142, 104);
    p.blob(cap, nc, white);
    p.blob(beard, nb, white);
    for (int i = 0; i < nc; i++) g1[2 * i] = cap[2 * i] * 1.03f, g1[2 * i + 1] = cap[2 * i + 1] * 1.02f + 1.8f;
    p.blob(g1, nc, rim);
    for (int i = 0; i < nb; i++) g1[2 * i] = beard[2 * i] * 1.03f, g1[2 * i + 1] = beard[2 * i + 1] * 1.02f + 1.8f;
    p.blob(g1, nb, rim);
    p.oval(-124, -19, 7.5f, 12, ear);
    p.oval(124, -19, 7.5f, 12, ear);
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
    const uint16_t orange = rgb(255, 126, 20);
    const float jaw = a.mouth * 7;
    Pen h{s, cx + modiSway(a) * k, cy, k};
    // combed strands + beard flow lines
    const uint16_t strand = rgb(192, 192, 189), flow = rgb(204, 204, 201);
    { const float c1[] = {-8, -80, -50, -84, -92, -72, -117, -48}; h.curve(c1, 4, 1.8f, strand); }
    { const float c2[] = {16, -81, 58, -86, 98, -73, 121, -48}; h.curve(c2, 4, 1.8f, strand); }
    for (int sd = -1; sd <= 1; sd += 2) {
      const float b1[] = {sd * 121.0f, beardY(18), sd * 113.0f, beardY(44), sd * 93.0f, beardY(64)};
      h.curve(b1, 3, 1.5f, flow);
      const float b2[] = {sd * 76.0f, beardY(66), sd * 56.0f, beardY(78 + jaw * 0.4f), sd * 34.0f, beardY(85 + jaw * 0.7f)};
      h.curve(b2, 3, 1.5f, flow);
    }
    // browline glasses: heavy orange top bar, lower rim, arched bridge, temples to the ears
    Pen px{s, 0, 0, 1};
    const float ex[2] = {g.lx, g.rx}, ew[2] = {g.lw, g.rw}, eh[2] = {g.lh, g.rh};
    for (int i = 0; i < 2; i++) {
      const int w = lroundf(ew[i] + 18 * k), hh = lroundf(eh[i] * 0.8f + 12 * k);
      const int x0 = lroundf(ex[i] - w / 2.0f), y0 = lroundf(g.y - hh / 2.0f + 4 * k);
      const int r = lroundf(14 * k);
      for (int d = 0; d < 2; d++) s.drawRoundRect(x0 + d, y0 + d, w - 2 * d, hh - 2 * d, max(1, r - d), orange);
      px.line(x0 + r * 0.45f, y0 + 1, x0 + w - r * 0.45f, y0 + 1, 3.6f * k, orange);
    }
    const float by = g.y - max(g.lh, g.rh) * 0.14f;
    const float inL = g.lx + g.lw / 2 + 9 * k, inR = g.rx - g.rw / 2 - 9 * k;
    { const float br[] = {inL, by, (inL + inR) / 2, by - 3.5f * k, inR, by}; px.curve(br, 3, 2.6f * k, orange); }
    px.line(g.lx - g.lw / 2 - 9 * k, by, h.cx - 120 * k, by + 4 * k, 2.2f * k, orange);
    px.line(g.rx + g.rw / 2 + 9 * k, by, h.cx + 120 * k, by + 4 * k, 2.2f * k, orange);
    const float t = fmodf(a.now, 5200.0f) / 800.0f;
    if (t < 1.0f) {
      const float fade = 1 - fabsf(2 * t - 1);
      for (int i = 0; i < 2; i++) {
        const float x = ex[i] - ew[i] / 2 + ew[i] * t;
        px.line(x + 7 * k, g.y - 14 * k, x + 12 * k, g.y, 1.6f * k, dim(255, 255, 255, 0.7f * fade));
      }
    }
    // mouth (opens with the chin), then the moustache over it
    const float m = a.mouth;
    if (m > 0.08f) {
      const float mo[] = {0, 60, 11, 61, 8, 63 + m * 7, 0, 64.5f + jaw, -8, 63 + m * 7, -11, 61};
      h.blob(mo, 6, rgb(66, 22, 24));
      if (m > 0.35f) { const float te[] = {0, 60.5f, 8.5f, 61.2f, 6, 63.2f, 0, 63.4f, -6, 63.2f, -8.5f, 61.2f}; h.blob(te, 6, rgb(236, 232, 226)); }
    } else {
      const float up = a.joy * 1.8f;
      const float sm[] = {-12, 60.5f - up, 0, 64 + a.joy * 1.2f, 12, 60.5f - up};
      h.curve(sm, 3, 2.6f, rgb(170, 96, 86));
    }
    const float lift = a.joy * 4 + m * 1.5f;
    const float half[9][2] = {{0, 47.5f}, {12, 45.5f}, {25, 48.5f}, {35, 55}, {41, 65 - lift}, {35, 63 - lift * 0.6f}, {24, 59}, {12, 57.5f}, {0, 58.5f}};
    for (int pass = 0; pass < 2; pass++) {
      const float gr = pass == 0 ? 1.1f : 1.0f;
      float xy[16 * 2];
      int n = 0;
      for (int i = 0; i < 9; i++, n++) xy[2 * n] = half[i][0] * gr, xy[2 * n + 1] = 54 + (half[i][1] - 54) * gr;
      for (int i = 7; i >= 1; i--, n++) xy[2 * n] = -half[i][0] * gr, xy[2 * n + 1] = 54 + (half[i][1] - 54) * gr;
      h.blob(xy, n, pass == 0 ? rgb(160, 160, 157) : rgb(246, 246, 244));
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

void CharFace::draw(TFT_eSprite &s, Character c, int cx, int cy, float k, Mood mood, uint32_t now, const EyeExpr &ex) {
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
  // Follow the eyes' animation: nod / laugh bob the head, pop / shy scale it, gaze sways it.
  open *= 1.0f - ex.lid;
  CharAnim a{now, open, ex.lookX * 0.8f, talk_ * flap, talk_, max(joy, max(ex.happy * 0.9f, ex.hearts))};
  a.happy = ex.happy;
  a.wink = ex.wink;
  a.hearts = ex.hearts;
  a.sparkles = ex.sparkles;
  a.stars = ex.stars;
  a.tears = ex.tears;
  const float kk = k * ex.scale;
  drawCharacter(s, c, cx + (int)(ex.lookX * 6 * kk), cy + (int)(breathe + ex.dy * 0.8f * kk + ex.lookY * 3 * kk), kk, a);
}
