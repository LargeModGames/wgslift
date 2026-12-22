// A street at night, far out of focus: each lamp becomes a disc of the same size.
#include "common.fxh"

float discSize = 0.05;

// The sum of the discs of one side of the street. The lamps stand in rows that meet at
// the end of the street.
half3 lamps(float2 p, float2 end, float2 way, half3 color, float seed, float drift)
{
    half3 sum = 0;
    for (int i = 0; i < 11; i++)
    {
        float s = i + seed;
        float t = frac(i / 11.0 + 0.04 * hash(s) + drift * time);
        float2 place = end + way * (0.03 + 1.25 * t * t) + 0.02 * float2(hash(s + 1) - 0.5, hash(s + 2) - 0.5);
        float size = discSize * lerp(0.62, 1.05, t);
        float2 d = (p - place) / size;
        // A lens with seven blades, brighter at its edge.
        float angle = atan2(d.y, d.x) + 0.3;
        float r = length(d) * lerp(1, cos(0.4488 - fmod(abs(angle), 0.8976)) / cos(0.4488), 0.35);
        half disc = smoothstep(1, 0.93, r) * (0.62 + 0.38 * r * r * r);
        half twinkle = 0.85 + 0.15 * sin(time * (1 + 2 * hash(s + 3)) + s);
        sum += color * disc * twinkle * lerp(0.35, 1.3, hash(s + 4)) * smoothstep(0, 0.08, t) * smoothstep(1, 0.9, t);
    }
    return sum;
}

float4 City(float2 uv : TEXCOORD0) : COLOR0
{
    float2 p = uv * float2(Aspect, 1);
    static const float2 End = float2(1.12, 0.5);
    const half3 sodium = half3(1.0, 0.46, 0.13), red = half3(1.0, 0.07, 0.04);
    const half3 white = half3(0.95, 0.88, 0.72), teal = half3(0.05, 0.62, 0.60), blue = half3(0.10, 0.20, 0.75);

    // The haze over the street, and the dark houses on both sides.
    half3 color = half3(0.010, 0.016, 0.034) + half3(0.085, 0.045, 0.030) * exp(-3.2 * length((p - End) * float2(0.75, 1.5)));

    // Street lamps, windows and signs.
    color += lamps(p, End, float2(-1.35, -0.62), sodium * 1.5, 3, 0);
    color += lamps(p, End, float2(0.85, -0.66), sodium * 1.3, 21, 0);
    color += lamps(p, End, float2(-1.50, -0.24), white * 0.35, 40, 0);
    color += lamps(p, End, float2(0.95, -0.22), teal * 0.9, 63, 0);
    color += lamps(p, End, float2(-1.10, -0.40), blue * 0.6, 88, 0);
    // Cars that go and cars that come, and the wet road below them.
    half3 cars = lamps(p, End, float2(-0.25, 0.30), red * 1.7, 104, -0.022)
               + lamps(p, End, float2(-0.95, 0.27), white * 1.6, 127, 0.03);
    float2 mirrored = float2(p.x, 2 * 0.83 - p.y);
    half3 road = lamps(mirrored, End, float2(-0.25, 0.30), red * 0.6, 104, -0.022)
               + lamps(mirrored, End, float2(-0.95, 0.27), white * 0.45, 127, 0.03);
    color += cars + road * smoothstep(0.6, 0.9, p.y);
    return float4(color, 1);
}

// The next smaller picture, for the mist: four samples weigh 4 x 4 texels.
sampler2D larger : register(s0);

float4 Shrink(float2 uv : TEXCOORD0) : COLOR0
{
    float2 step = 0.375 * resolution.zw;  // of the picture that this one is made from
    return 0.25 * (tex2D(larger, uv + step) + tex2D(larger, uv - step)
        + tex2D(larger, uv + step * float2(1, -1)) + tex2D(larger, uv - step * float2(1, -1)));
}
