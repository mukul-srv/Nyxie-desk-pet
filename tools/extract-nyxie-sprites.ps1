$ErrorActionPreference = 'Stop'
$repoRoot = Split-Path -Parent $PSScriptRoot
$artRoot = Join-Path $repoRoot 'companion\assets\nyxie'
$sourceDir = Join-Path $artRoot 'reference'
$outputDir = Join-Path $artRoot 'sprites'

Add-Type -AssemblyName System.Drawing
$gdiAssembly = [AppDomain]::CurrentDomain.GetAssemblies() | Where-Object { $_.GetName().Name -eq 'System.Private.Windows.GdiPlus' } | Select-Object -First 1
$coreAssembly = [AppDomain]::CurrentDomain.GetAssemblies() | Where-Object { $_.GetName().Name -eq 'System.Private.Windows.Core' } | Select-Object -First 1
Add-Type -ReferencedAssemblies @([System.Drawing.Bitmap].Assembly.Location, [System.Drawing.Rectangle].Assembly.Location, $gdiAssembly.Location, $coreAssembly.Location) -TypeDefinition @'
using System;
using System.Drawing;
using System.Drawing.Imaging;
using System.Runtime.InteropServices;

public static class NyxieSpriteExtractor {
    static bool IsInk(byte[] p, int i) {
        int b = p[i], g = p[i + 1], r = p[i + 2];
        return Math.Max(r, Math.Max(g, b)) < 170 && !IsSheetLime(p, i);
    }

    static bool IsSheetLime(byte[] p, int i) {
        int b = p[i], g = p[i + 1], r = p[i + 2];
        return g > 50 && g > r * 1.08 && g > b * 1.22;
    }

    static void CutOutSheetBackground(byte[] pixels, int width, int height, int stride) {
        int count = width * height;
        // Keep the largest connected ink shape: the cat. Sheet grain and drawn action marks
        // are separate shapes and are excluded; lime eye and mouth cutouts remain enclosed.
        var seen = new bool[count];
        var queue = new int[count];
        var labels = new int[count];
        var sizes = new int[count];
        int largest = 0;
        int componentCount = 0;
        for (int start = 0; start < count; start++) {
            int startX = start % width, startY = start / width;
            if (seen[start] || !IsInk(pixels, startY * stride + startX * 4)) continue;
            int head = 0, tail = 0;
            seen[start] = true; queue[tail++] = start;
            while (head < tail) {
                int idx = queue[head++], x = idx % width, y = idx / width;
                for (int dy = -1; dy <= 1; dy++) for (int dx = -1; dx <= 1; dx++) {
                    if (dx == 0 && dy == 0) continue;
                    int nx = x + dx, ny = y + dy;
                    if (nx < 0 || nx >= width || ny < 0 || ny >= height) continue;
                    int next = ny * width + nx;
                    if (seen[next] || !IsInk(pixels, ny * stride + nx * 4)) continue;
                    seen[next] = true; queue[tail++] = next;
                }
            }
            sizes[componentCount + 1] = tail;
            for (int i = 0; i < tail; i++) labels[queue[i]] = componentCount + 1;
            largest = Math.Max(largest, tail);
            componentCount++;
        }
        if (largest == 0) throw new InvalidOperationException("No dark mascot silhouette was found in this crop.");

        // Keep every substantial ink component, not only the biggest one. This keeps
        // detached props such as the skateboard while dropping tiny sheet-grain flecks.
        int minComponent = Math.Max(45, largest / 900);
        var art = new bool[count];
        for (int idx = 0; idx < count; idx++) {
            int label = labels[idx];
            art[idx] = label > 0 && sizes[label] >= minComponent;
        }

        // Expand a little to keep distressed flecks close to the painted ink.
        var nearArt = new bool[count];
        for (int idx = 0; idx < count; idx++) {
            if (!art[idx]) continue;
            int x = idx % width, y = idx / width;
            for (int dy = -3; dy <= 3; dy++) for (int dx = -3; dx <= 3; dx++) {
                if (dx * dx + dy * dy > 9) continue;
                int nx = x + dx, ny = y + dy;
                if (nx >= 0 && nx < width && ny >= 0 && ny < height) nearArt[ny * width + nx] = true;
            }
        }

        // Flood only the recognizable neon sheet color from the crop edges.
        // Enclosed lime eyes, mouth, and props stay as part of the original art.
        var outside = new bool[count];
        int floodHead = 0, floodTail = 0;
        Action<int> addOutside = (idx) => {
            int x = idx % width, y = idx / width;
            if (!outside[idx] && IsSheetLime(pixels, y * stride + x * 4)) {
                outside[idx] = true; queue[floodTail++] = idx;
            }
        };
        for (int x = 0; x < width; x++) { addOutside(x); addOutside((height - 1) * width + x); }
        for (int y = 0; y < height; y++) { addOutside(y * width); addOutside(y * width + width - 1); }
        while (floodHead < floodTail) {
            int idx = queue[floodHead++], x = idx % width, y = idx / width;
            for (int dy = -1; dy <= 1; dy++) for (int dx = -1; dx <= 1; dx++) {
                if (dx == 0 && dy == 0) continue;
                int nx = x + dx, ny = y + dy;
                if (nx < 0 || nx >= width || ny < 0 || ny >= height) continue;
                int next = ny * width + nx;
                if (!outside[next] && IsSheetLime(pixels, ny * stride + nx * 4)) {
                    outside[next] = true; queue[floodTail++] = next;
                }
            }
        }
        for (int idx = 0; idx < count; idx++) {
            int offset = (idx / width) * stride + (idx % width) * 4;
            bool enclosedLime = IsSheetLime(pixels, offset) && !outside[idx];
            if (!art[idx] && !enclosedLime && !(nearArt[idx] && !outside[idx]))
                pixels[offset + 3] = 0;
        }
    }

    static void ClearRect(byte[] pixels, int width, int height, int stride, int x, int y, int w, int h) {
        int x1 = Math.Min(width, x + w), y1 = Math.Min(height, y + h);
        for (int yy = Math.Max(0, y); yy < y1; yy++) for (int xx = Math.Max(0, x); xx < x1; xx++) {
            pixels[yy * stride + xx * 4 + 3] = 0;
        }
    }

    static Rectangle ContentBounds(byte[] pixels, int width, int height, int stride, int pad) {
        int left = width, top = height, right = -1, bottom = -1;
        for (int y = 0; y < height; y++) for (int x = 0; x < width; x++) {
            if (pixels[y * stride + x * 4 + 3] == 0) continue;
            left = Math.Min(left, x); top = Math.Min(top, y);
            right = Math.Max(right, x); bottom = Math.Max(bottom, y);
        }
        if (right < left || bottom < top) throw new InvalidOperationException("The crop contains no mascot pixels.");
        left = Math.Max(0, left - pad); top = Math.Max(0, top - pad);
        right = Math.Min(width - 1, right + pad); bottom = Math.Min(height - 1, bottom + pad);
        return new Rectangle(left, top, right - left + 1, bottom - top + 1);
    }

    public static void Extract(string source, string destination, int x, int y, int width, int height, int[] eraseRects, int[] eraseAfterTrimRects) {
        using (var original = new Bitmap(source))
        using (var crop = new Bitmap(width, height, PixelFormat.Format32bppArgb)) {
            if (x < 0 || y < 0 || x + width > original.Width || y + height > original.Height)
                throw new ArgumentOutOfRangeException("crop", "Crop lies outside its source sheet.");
            using (var g = Graphics.FromImage(crop)) {
                g.DrawImage(original, new Rectangle(0, 0, width, height), new Rectangle(x, y, width, height), GraphicsUnit.Pixel);
            }
            var rect = new Rectangle(0, 0, width, height);
            var data = crop.LockBits(rect, ImageLockMode.ReadWrite, PixelFormat.Format32bppArgb);
            var pixels = new byte[data.Stride * height];
            Marshal.Copy(data.Scan0, pixels, 0, pixels.Length);
            CutOutSheetBackground(pixels, width, height, data.Stride);
            if (eraseRects != null) for (int i = 0; i + 3 < eraseRects.Length; i += 4)
                ClearRect(pixels, width, height, data.Stride, eraseRects[i], eraseRects[i + 1], eraseRects[i + 2], eraseRects[i + 3]);
            var bounds = ContentBounds(pixels, width, height, data.Stride, 5);
            using (var trimmed = new Bitmap(bounds.Width, bounds.Height, PixelFormat.Format32bppArgb)) {
                var output = trimmed.LockBits(new Rectangle(0, 0, bounds.Width, bounds.Height), ImageLockMode.WriteOnly, PixelFormat.Format32bppArgb);
                var outPixels = new byte[output.Stride * bounds.Height];
                for (int row = 0; row < bounds.Height; row++)
                    Buffer.BlockCopy(pixels, (bounds.Y + row) * data.Stride + bounds.X * 4, outPixels, row * output.Stride, bounds.Width * 4);
                // Some nearby doodle marks survive the connected-component filter.
                // Clear those only after trimming so the sprite's established canvas
                // and every animated-part coordinate remain unchanged.
                if (eraseAfterTrimRects != null) for (int i = 0; i + 3 < eraseAfterTrimRects.Length; i += 4)
                    ClearRect(outPixels, bounds.Width, bounds.Height, output.Stride, eraseAfterTrimRects[i], eraseAfterTrimRects[i + 1], eraseAfterTrimRects[i + 2], eraseAfterTrimRects[i + 3]);
                Marshal.Copy(outPixels, 0, output.Scan0, outPixels.Length);
                trimmed.UnlockBits(output);
                crop.UnlockBits(data);
                trimmed.Save(destination, ImageFormat.Png);
            }
        }
    }
}
'@

New-Item -ItemType Directory -Path $outputDir -Force | Out-Null
$stickerSheet = Join-Path $sourceDir 'Neon Lime Cat Doodle Sticker Sheet.png'
$characterSheet = Join-Path $sourceDir 'Neon Cat Chaos Character Sheet.png'
$sprites = @(
    @{ Name='idle'; Sheet=$stickerSheet; X=468; Y=184; W=466; H=359; Erase=@(); EraseAfterTrim=@(0,0,31,200,450,0,16,116) },
    @{ Name='happy'; Sheet=$stickerSheet; X=512; Y=576; W=456; H=430; Erase=@(0,35,116,82) },
    @{ Name='surprised'; Sheet=$stickerSheet; X=954; Y=706; W=462; H=330; Erase=@(416,135,46,80) },
    @{ Name='grumpy'; Sheet=$stickerSheet; X=50; Y=500; W=470; H=516; Erase=@(0,24,68,128) },
    @{ Name='skate'; Sheet=$stickerSheet; X=916; Y=44; W=460; H=522; Erase=@(370,40,90,140) },
    @{ Name='sleep'; Sheet=$characterSheet; X=305; Y=327; W=328; H=173; Erase=@() },
    @{ Name='angry'; Sheet=$characterSheet; X=890; Y=43; W=234; H=212; Erase=@() },
    @{ Name='peek'; Sheet=$characterSheet; X=1158; Y=78; W=268; H=185; Erase=@(240,0,28,88) },
    @{ Name='tea'; Sheet=$characterSheet; X=892; Y=528; W=248; H=219; Erase=@() },
    @{ Name='box'; Sheet=$characterSheet; X=632; Y=525; W=248; H=222; Erase=@() }
)

foreach ($sprite in $sprites) {
    $destination = Join-Path $outputDir ($sprite.Name + '.png')
    [NyxieSpriteExtractor]::Extract($sprite.Sheet, $destination, $sprite.X, $sprite.Y, $sprite.W, $sprite.H, [int[]]$sprite.Erase, [int[]]$sprite.EraseAfterTrim)
    Write-Host "$($sprite.Name): $destination"
}
