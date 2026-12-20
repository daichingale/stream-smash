using System;
using System.Collections.Generic;
using System.Drawing;
using System.Text;

// Byte mode, level L. Keep the existing small pairing symbol for remote control.
sealed class PairingQr
{
    readonly int Version, Size, DataLength, ParityLength, Blocks;
    readonly bool[,] dark, reserved;

    PairingQr(int length)
    {
        if (length <= 53) {
            Version = 3; DataLength = 55; ParityLength = 15; Blocks = 1;
        } else if (length <= 192) {
            Version = 8; DataLength = 194; ParityLength = 24; Blocks = 2;
        } else if (length <= 367) {
            Version = 12; DataLength = 370; ParityLength = 24; Blocks = 4;
        } else throw new ArgumentException("URL is too long for QR");
        Size = Version * 4 + 17;
        dark = new bool[Size, Size];
        reserved = new bool[Size, Size];
    }

    public static Bitmap Draw(string value)
    {
        byte[] bytes = Encoding.UTF8.GetBytes(value);
        var qr = new PairingQr(bytes.Length);
        qr.Patterns();
        byte[] data = qr.Encode(bytes);
        int best = 0, lowest = int.MaxValue;
        for (int mask = 0; mask < 8; mask++) {
            qr.Fill(data, mask);
            int score = qr.Penalty();
            if (score < lowest) { lowest = score; best = mask; }
        }
        qr.Fill(data, best);
        return qr.Render();
    }

    Bitmap Render()
    {
        int pixel = Version == 12 ? 5 : Version == 8 ? 6 : 7;
        const int border = 4;
        var bitmap = new Bitmap((Size + 2 * border) * pixel, (Size + 2 * border) * pixel);
        using (var art = Graphics.FromImage(bitmap)) {
            art.Clear(Color.White);
            for (int y = 0; y < Size; y++)
                for (int x = 0; x < Size; x++)
                    if (dark[x, y]) art.FillRectangle(Brushes.Black, (x + border) * pixel, (y + border) * pixel, pixel, pixel);
        }
        return bitmap;
    }

    void Set(int x, int y, bool value)
    {
        if (x < 0 || y < 0 || x >= Size || y >= Size) return;
        dark[x, y] = value;
        reserved[x, y] = true;
    }

    void Finder(int cx, int cy, int radius)
    {
        for (int dy = -radius; dy <= radius; dy++) {
            for (int dx = -radius; dx <= radius; dx++) {
                int distance = Math.Max(Math.Abs(dx), Math.Abs(dy));
                Set(cx + dx, cy + dy, radius == 4 ? distance != 2 && distance != 4 : distance != 1);
            }
        }
    }

    void Patterns()
    {
        for (int i = 0; i < Size; i++) { Set(6, i, i % 2 == 0); Set(i, 6, i % 2 == 0); }
        Finder(3, 3, 4); Finder(Size - 4, 3, 4); Finder(3, Size - 4, 4);
        if (Version == 3) Finder(22, 22, 2);
        else {
            int[] centers = { 6, Size / 2, Size - 7 };
            foreach (int x in centers)
                foreach (int y in centers)
                    if (!((x == 6 && (y == 6 || y == Size - 7)) || (y == 6 && x == Size - 7)))
                        Finder(x, y, 2);

            // Versions 7+ carry two copies of the BCH-protected version.
            int remainder = Version;
            for (int i = 0; i < 12; i++)
                remainder = (remainder << 1) ^ ((remainder >> 11) * 0x1f25);
            int versionBits = (Version << 12) | remainder;
            for (int i = 0; i < 18; i++) {
                int x = Size - 11 + i % 3, y = i / 3;
                bool on = ((versionBits >> i) & 1) != 0;
                Set(x, y, on); Set(y, x, on);
            }
        }
    }

    void FormatBits(int mask)
    {
        int data = 8 | mask; // Level L
        int remainder = data;
        for (int i = 0; i < 10; i++)
            remainder = (remainder << 1) ^ ((remainder >> 9) * 0x537);
        int format = ((data << 10) | remainder) ^ 0x5412;
        Func<int, bool> bit = i => ((format >> i) & 1) != 0;
        for (int i = 0; i < 6; i++) Set(8, i, bit(i));
        Set(8, 7, bit(6)); Set(8, 8, bit(7)); Set(7, 8, bit(8));
        for (int i = 9; i < 15; i++) Set(14 - i, 8, bit(i));
        for (int i = 0; i < 8; i++) Set(Size - 1 - i, 8, bit(i));
        for (int i = 8; i < 15; i++) Set(8, Size - 15 + i, bit(i));
        Set(8, Size - 8, true);
    }

    static bool Mask(int mask, int x, int y)
    {
        switch (mask) {
            case 0: return (x + y) % 2 == 0;
            case 1: return y % 2 == 0;
            case 2: return x % 3 == 0;
            case 3: return (x + y) % 3 == 0;
            case 4: return (x / 3 + y / 2) % 2 == 0;
            case 5: return x * y % 2 + x * y % 3 == 0;
            case 6: return (x * y % 2 + x * y % 3) % 2 == 0;
            default: return ((x + y) % 2 + x * y % 3) % 2 == 0;
        }
    }

    int Penalty()
    {
        int score = 0, count = 0;
        for (int row = 0; row < Size; row++) {
            for (int axis = 0; axis < 2; axis++) {
                int run = 0, bits = 0;
                bool previous = false;
                for (int i = 0; i < Size; i++) {
                    bool on = axis == 0 ? dark[i, row] : dark[row, i];
                    run = on == previous ? run + 1 : 1;
                    previous = on;
                    if (run >= 5) score += run == 5 ? 3 : 1;
                    bits = ((bits << 1) | (on ? 1 : 0)) & 0x7ff;
                    // Avoid false finder patterns (00001011101 and 10111010000).
                    if (i >= 10 && (bits == 0x05d || bits == 0x5d0)) score += 40;
                    if (axis != 0) continue;
                    if (on) count++;
                    if (i > 0 && row > 0 && dark[i-1,row] == on &&
                        dark[i,row-1] == on && dark[i-1,row-1] == on) score += 3;
                }
            }
        }
        return score + 10 * (Math.Abs(count * 20 - 10 * Size * Size) / (Size * Size));
    }

    void Fill(byte[] data, int mask)
    {
        FormatBits(mask);
        int index = 0;
        bool up = true;
        for (int right = Size - 1; right >= 1; right -= 2) {
            if (right == 6) right--;
            for (int row = 0; row < Size; row++) {
                int y = up ? Size - 1 - row : row;
                for (int x = right; x >= right - 1; x--) {
                    if (reserved[x, y]) continue;
                    bool value = index < data.Length * 8 && ((data[index / 8] >> (7 - index % 8)) & 1) != 0;
                    dark[x, y] = value ^ Mask(mask, x, y);
                    index++;
                }
            }
            up = !up;
        }
    }

    byte[] Encode(byte[] input)
    {
        var bits = new List<int>();
        Add(bits, 4, 4);
        Add(bits, input.Length, Version < 10 ? 8 : 16);
        foreach (byte b in input) Add(bits, b, 8);
        Add(bits, 0, 4);
        var data = new byte[DataLength];
        for (int i = 0; i < bits.Count; i++) data[i / 8] |= (byte)(bits[i] << (7 - i % 8));
        for (int i = bits.Count / 8; i < DataLength; i++) data[i] = (i - bits.Count / 8) % 2 == 0 ? (byte)236 : (byte)17;
        var divisor = new byte[ParityLength];
        divisor[ParityLength - 1] = 1;
        byte root = 1;
        for (int i = 0; i < ParityLength; i++) {
            for (int j = 0; j < divisor.Length; j++) {
                divisor[j] = Multiply(divisor[j], root);
                if (j + 1 < divisor.Length) divisor[j] ^= divisor[j + 1];
            }
            root = Multiply(root, 2);
        }
        // Interleave short blocks first (12-L has 92,92,93,93 data bytes).
        var result = new List<byte>(DataLength + Blocks * ParityLength);
        var parity = new byte[Blocks][];
        int width = DataLength / Blocks, shortCount = Blocks - DataLength % Blocks;
        for (int block = 0, offset = 0; block < Blocks; block++) {
            int length = width + (block < shortCount ? 0 : 1);
            var remainder = parity[block] = new byte[ParityLength];
            for (int i = 0; i < length; i++) {
                byte factor = (byte)(data[offset++] ^ remainder[0]);
                Array.Copy(remainder, 1, remainder, 0, ParityLength - 1);
                remainder[ParityLength - 1] = 0;
                for (int j = 0; j < remainder.Length; j++) remainder[j] ^= Multiply(divisor[j], factor);
            }
        }
        for (int i = 0; i <= width; i++)
            for (int block = 0; block < Blocks; block++)
                if (i < width || block >= shortCount)
                    result.Add(data[block * width + Math.Max(0, block - shortCount) + i]);
        for (int i = 0; i < ParityLength; i++)
            for (int block = 0; block < Blocks; block++) result.Add(parity[block][i]);
        return result.ToArray();
    }

    static void Add(List<int> bits, int value, int count)
    {
        for (int i = count - 1; i >= 0; i--) bits.Add((value >> i) & 1);
    }

    static byte Multiply(byte a, byte b)
    {
        int result = 0;
        for (int i = 7; i >= 0; i--) result = (result << 1) ^ ((result >> 7) * 0x11d) ^ (((b >> i) & 1) * a);
        return (byte)result;
    }
}
