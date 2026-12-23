//! # Every form where one operand changes a variable and another one reads it.
//! compute 1
//! hlsl 2018
//! reference d3d11
//! output result: int[123] = 0
RWStructuredBuffer<int> result : register(u0);
struct M { int v; };
static int g;
static int one = 1;
static int zero = 0;
static int arr[4];

int f() { g = g * 3 + 1; return g; }
int two(int a) { return a * 2; }
int all_of_arr() { return arr[0] + 2 * arr[1] + 3 * arr[2] + 4 * arr[3]; }

void reset()
{
    g = 1;
    arr[0] = 10; arr[1] = 20; arr[2] = 30; arr[3] = 40;
}

#define TEST(i, value) reset(); result[i] = (int)(value);

[numthreads(1, 1, 1)]
void main()
{
    TEST(0, f() - g)
    TEST(1, g - f())
    TEST(2, f() * 100 + g)
    TEST(3, g * 100 + f())
    TEST(4, f() > g)
    TEST(5, g > f())
    TEST(6, f() == g)
    TEST(7, (f() & 7) << (g & 3))
    TEST(8, (g & 7) << (f() & 3))
    TEST(9, (f() > 0) && (g > 5) ? 3 : 4)
    TEST(10, (g > 5) && (f() > 0) ? 3 : 4)
    TEST(11, (f() > 100) || (g > 5) ? 3 : 4)
    TEST(12, (g > 5) || (f() > 5) ? 3 : 4)
    TEST(13, f() > 0 ? g : 7)
    TEST(14, f() < 0 ? 7 : g)
    TEST(15, f() < 0 ? g : g * 2)
    TEST(16, g > 3 ? f() : 7)
    TEST(17, g > 100 ? 7 : f())
    TEST(18, one ? f() : g)
    TEST(19, zero ? g : f())
    TEST(20, one ? g : f())
    TEST(21, zero ? f() : g)
    TEST(22, !(f()) ? 7 : g)
    TEST(23, (f() > g) ? g : f())
    TEST(24, (f() > 0 ? 3 : 5, g))
    TEST(25, (one ? f() : 5) * 100 + g)
    TEST(26, g * 100 + (one ? f() : 5))
    TEST(27, (zero ? f() : 5) * 100 + g)
    TEST(28, (f() > 0 ? g : 7) * 100 + g)
    TEST(29, g * 100 + (f() < 0 ? 7 : g))
    TEST(30, two(f() > 0 ? g : 7))
    TEST(31, two(f() < 0 ? 7 : g))
    TEST(32, f() < 0 ? 1 : f() < 0 ? 2 : g)
    TEST(33, g > 100 ? 1 : f() > 100 ? 2 : g)
    TEST(34, f() > 100 ? 1 : g > 100 ? 2 : f())
    TEST(35, f() < 0 ? 1 : (one ? g : 9))
    TEST(36, f() < 0 ? 1 : g < 0 ? 2 : g > 900 ? 3 : g > 800 ? 4 : g > 700 ? 5 : g > 600 ? 6 : g > 500 ? 7 : g > 400 ? 8 : g > 300 ? 9 : g)
    TEST(37, dot(int2(f(), g), int2(100, 1)))
    TEST(38, dot(int2(g, f()), int2(100, 1)))
    TEST(39, dot(int3(f(), g, f()), int3(10000, 100, 1)))
    TEST(40, dot(int3(int2(g, f()), g), int3(10000, 100, 1)))
    TEST(41, dot(int2(f(), g).yx, int2(100, 1)))
    TEST(42, (int2(f(), g) * int2(100, 1)).x + g)
    TEST(43, (int2(g, 1) + f()).x)
    TEST(44, (int2(f(), 1) + g).x)
    TEST(45, (f()).xx.y - g)
    TEST(46, g - (f()).xx.y)
    TEST(47, dot(f() > 0 ? int2(g, 5) : int2(7, 8), int2(100, 1)))
    TEST(48, dot(f() < 0 ? int2(7, 8) : int2(g, 5), int2(100, 1)))
    TEST(49, dot(int2(f(), 1) < int2(0, 5) ? int2(g, 5) : int2(9, g), int2(100, 1)))
    TEST(50, dot(int2(f(), 1) < int2(0, 5) ? 6 : int2(9, g), int2(100, 1)))
    TEST(51, max(f(), g))
    TEST(52, min(g, f()))
    TEST(53, clamp(f(), g, 1000))
    TEST(54, clamp(g, 0, f()))
    TEST(55, mad(f(), 100, g))
    TEST(56, mad(g, 100, f()))
    TEST(57, mad(2, f(), g))
    TEST(58, abs(f()) - g)
    TEST(59, g - abs(f()))
    TEST(60, sign(f()) + g)
    TEST(61, (int)pow(2.0, f() & 3) + g)
    TEST(62, (int)lerp(f(), g, 0.5))
    TEST(63, (int)step(f(), g) * 100 + g)
    TEST(64, arr[f() & 3] - g)
    TEST(65, g - arr[f() & 3])
    TEST(66, arr[f() & 3] * 100 + arr[g & 3])
    TEST(67, arr[g & 3] * 100 + f())
    TEST(68, arr[(f() - g) & 3])
    TEST(69, arr[(g + f()) & 3] + g)
    TEST(70, int4(4, 5, 6, 7)[f() & 3] * 100 + g)
    TEST(71, g * 100 + int4(4, 5, 6, 7)[f() & 3])
    TEST(72, int2x2(1, 2, 3, 4)[f() & 1][g & 1])
    TEST(73, int2x2(1, 2, 3, 4)[g & 1][f() & 1])
    TEST(74, determinant(float2x2(f(), g, g, 1)))
    TEST(75, (f() > 0 ? int2x2(g, 1, 2, 3) : int2x2(4, 5, 6, 7))[0][0])
    TEST(76, (f() < 0 ? int2x2(4, 5, 6, 7) : int2x2(g, 1, 2, 3))[0][0])
    TEST(77, -(f()) + g)
    TEST(78, g + -(f()))
    TEST(79, ~(f()) ^ g)
    TEST(80, (float)(f()) / 2 + g)
    TEST(81, (int)((float)(f()) / 2) + g)
    TEST(82, (uint)(f()) + g)
    TEST(83, !(f()) + g)
    TEST(84, g + !(f()))
    TEST(85, (f(), g))
    TEST(86, (g, f()))
    TEST(87, (f(), g) * 100 + (f(), g))
    TEST(88, (f() % 5) * (g % 7))
    TEST(89, (f() + g) * (g + f()))
    TEST(90, ((f() + 1) + g) + ((g + 1) + f()))
    { reset(); int r = 0; int x = g; x += f(); r = x * 100 + g; result[91] = r; }
    { reset(); int r = 0; int x = g; x -= f() < 0 ? 7 : g; r = x; result[92] = r; }
    { reset(); int r = 0; g += f(); r = g; result[93] = r; }
    { reset(); int r = 0; g = f() - g; r = g; result[94] = r; }
    { reset(); int r = 0; g -= f(); r = g; result[95] = r; }
    { reset(); int r = 0; arr[g & 3] = f(); r = all_of_arr(); result[96] = r; }
    { reset(); int r = 0; arr[f() & 3] = g; r = all_of_arr(); result[97] = r; }
    { reset(); int r = 0; arr[(f() < 0 ? 7 : g) & 3] = 5; r = all_of_arr(); result[98] = r; }
    { reset(); int r = 0; if (f() > g) r = 1; else r = 2; result[99] = r; }
    { reset(); int r = 0; if ((f() > 0 ? g : 7) > 5) r = g; else r = 2; result[100] = r; }
    { reset(); int r = 0; if ((f() < 0 ? 7 : g) > 5) r = g; else r = 2; result[101] = r; }
    { reset(); int r = 0; if (f() < 0 || g > 5) r = g; else r = 2; result[102] = r; }
    { reset(); int r = 0; if (f() > 0 && g > 5) r = g; else r = 2; result[103] = r; }
    { reset(); int r = 0; if (!(f() > 0 && g > 5)) r = g; else r = 2; result[104] = r; }
    { reset(); int r = 0; switch (f() < 0 ? 7 : g) { case 1: r = 1; break; case 4: r = 2; break; case 5: r = 3; break; case 2: r = 4; break; case 3: r = 5; break; case 7: r = 6; break; default: r = g; break; } result[105] = r; }
    { reset(); int r = 0; int n = 0; for (int i = f() < 0 ? 7 : g; i < 60 && n < 4; i += f() < 0 ? 7 : g) { n++; r = r * 3 + i; } result[106] = r; }
    { reset(); int r = 0; int n = 0; while (n < 3 && (f() < 0 ? 7 : g) < 90) { n++; r = r * 3 + g; } result[107] = r; }
    { reset(); int r = 0; int n = 0; do { n++; r = r * 3 + g; } while (n < 3 && (f() < 0 ? 7 : g) < 90); result[108] = r; }
    { reset(); int r = 0; int2 v = { f(), g }; r = v.x * 100 + v.y; result[109] = r; }
    { reset(); int r = 0; int a[2] = { f(), g }; r = a[0] * 100 + a[1]; result[110] = r; }
    { reset(); int r = 0; int a[2] = { g, f() }; r = a[0] * 100 + a[1]; result[111] = r; }
    { reset(); int r = 0; M m = { f() }; r = m.v * 100 + g; result[112] = r; }
    { reset(); int r = 0; int2 v = g; v.x = f(); r = v.x * 100 + v.y; result[113] = r; }
    { reset(); int r = 0; int2 v = 1; v[g & 1] = f(); r = v.x * 100 + v.y; result[114] = r; }
    { reset(); int r = 0; int2 v = 1; v[f() & 1] = g; r = v.x * 100 + v.y; result[115] = r; }
    { reset(); int r = 0; int2 v = 1; v.yx = int2(f(), g); r = v.x * 100 + v.y; result[116] = r; }
    { reset(); int r = 0; int x = f(), y = g; r = x * 100 + y; result[117] = r; }
    { reset(); int r = 0; int x = f() < 0 ? 7 : g, y = x + g; r = y; result[118] = r; }
    { reset(); int r = 0; int x; int y = (x = f()) * 100 + g; r = x + y; result[119] = r; }
    { reset(); int r = 0; const int c = f() < 0 ? 7 : g; g = 90; r = c; result[120] = r; }
    { reset(); int r = 0; const int c = g; f(); r = c; result[121] = r; }
    { reset(); int r = 0; const int c = g + f(); f(); r = c * 100 + g; result[122] = r; }
}
