//! # FXC computes plain integers with 32 bits, and DXC with 64.
//! compute 1
//! hlsl 2018
//! reference d3d11
//! output result: int[16] = 0
//! output ratio: float[8] = 0
RWStructuredBuffer<int> result : register(u0);
RWStructuredBuffer<float> ratio : register(u1);

static const int Big = 2147483647;
static const int Wrapped = Big + 1;
static const uint Mask = 0xffffffff;
static const float Third = 1 / 3;
static const float RealThird = 1 / 3.0;
static const int Sizes[3] = { 1 << 3, 7 % 4, -7 / 2 };
cbuffer Unused { float unused; };

[numthreads(1, 1, 1)]
void main()
{
    result[0] = Wrapped;
    result[1] = 1 << 33;
    result[2] = -1 >> 31;
    result[3] = Mask >> 28;
    result[4] = Mask / 2;
    result[5] = Sizes[0] * 100 + Sizes[1] * 10 + Sizes[2];
    result[6] = -7 % 3;
    result[7] = (int)-2.75;
    result[8] = 5 / 2 * 2.0;
    result[9] = 0x80000000 / 2;
    result[10] = ~0u == Mask ? 1 : 2;
    result[11] = (uint)-1 > 0 ? 1 : 2;
    result[12] = 3 > 2 > 1;
    result[13] = -1 < 1u;
    result[14] = 010 + 0x10;
    result[15] = !5 + !0;
    ratio[0] = Third;
    ratio[1] = RealThird;
    ratio[2] = 7 / 2;
    ratio[3] = 7 / 2.0;
    ratio[4] = 1e10 * 1e-10;
    ratio[5] = 0.1 + 0.2;
    ratio[6] = (float)(16777216 + 1);
    ratio[7] = 3.0 % 2 + -3.5 % 2;
}
