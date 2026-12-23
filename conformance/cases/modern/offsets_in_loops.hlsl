//! # Offsets that become constant when loops are unrolled and functions are inlined.
//! pixel 16x16
//! texture color: 2d 16x16 rgba32f = noise(9)
//! texture depth: 2d 8x8 depth32f = noise(12)
//! sampler hard: point clamp
//! sampler shadow: point clamp less_equal
//! input TEXCOORD0: u(0,1) v(0,1)
//! tolerance abs=1e-5
Texture2D<float4> color;
Texture2D<float> depth;
SamplerState hard;
SamplerComparisonState shadow;
static int2 disc[3] = { int2(0, 1), int2(2, -3), int2(-4, 5) };

float lit(Texture2D<float> map, float2 uv) {
    const int level = 2;
    float sum = 0;
    [unroll] for (int i = -level; i <= level; i++)
        [unroll] for (int j = -level; j <= level; j++)
            sum += map.SampleCmpLevelZero(shadow, uv, 0.5, int2(i, j)) * (i + 3 * j);
    return sum / 25;
}

float4 fetch(float2 uv, int2 offset) { return color.SampleLevel(hard, uv, 0, offset); }

float4 row(float2 uv, int y, float weight) {
    float4 sum = 0;
    for (int x = -1; x < 2; x += 2) sum += fetch(uv, int2(x, y)) * weight * x;
    return sum;
}

float4 main(float4 p : SV_Position, float2 uv : TEXCOORD0) : SV_Target {
    float4 o = lit(depth, uv);
    o += row(uv, 0, 0.5) + row(uv, 0, 0.25) * row(uv, 3, 1);
    for (int i = 0; i < 3; i++) o += color.SampleLevel(hard, uv, 0, disc[i]) * i;
    for (int y = -1; y <= 1; y++) {
        for (int x = -1; x <= 1; x++) {
            if (x == 0 && y == 0) continue;
            if (x == 1 && y == 1) break;
            o += color.SampleLevel(hard, uv, 0, int2(x, y)) * (x - y * 0.5);
            if (o.x > 1.5) o.y += 0.25;
        }
    }
    [unroll] for (int k = 0; k < 4; k++) {
        o.z += color.SampleLevel(hard, uv, 0, int2(k, -k)).z;
        if (o.z > 1) break;
        o.w += k;
    }
    int step = 3;
    do {
        o += fetch(uv.yx, step);
        step -= 2;
    } while (step > -4);
    return o + color.Load(int3(p.xy, 0), int2(1, -2));
}
