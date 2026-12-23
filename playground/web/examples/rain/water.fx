// The water on the glass. `Wipe` remembers where a drop or the pointer took the mist
// away, and `Height` draws the surface of all drops.
#include "common.fxh"

sampler2D wiped : register(s0);

float drops;

// 1 where the glass is clear. The mist comes back slowly.
float4 Wipe(float2 uv : TEXCOORD0) : COLOR0
{
    float2 p = uv * float2(Aspect, 1);
    half clear = tex2D(wiped, uv).r * 0.9984 - 0.0004;
    for (int i = 0; i < DROPS; i++)
    {
        float3 drop = runningDrop(i);
        float2 d = (p - drop.xy) / (drop.z * 0.8);
        clear = max(clear, smoothstep(1.0, 0.75, length(d)));
    }
    float2 finger = (p - mouse * float2(Aspect, 1)) / 0.04;
    clear = max(clear, mouseDown * smoothstep(1, 0.7, length(finger)));
    return clear;
}

// Water on glass is flatter than half a ball.
float dome(float r2) { return 0.8 * pow(saturate(1 - r2), 0.72); }

// A drop that hangs still: some cells of a grid have one.
// `small`: how rare the large ones are. `sticky`: how much of a wipe it survives.
half stillDrops(float2 p, float2 offset, float cells, float share, float small, float sticky)
{
    float2 at = (p + offset) * cells;
    float2 cell = floor(at);
    float kind = hash2(cell);
    // Some places have many drops, and others have few.
    share *= 1 + 0.8 * sin(cell.x * 0.23 + 2 * sin(cell.y * 0.13)) * sin(cell.y * 0.29);
    // It grows, and at the end it dries.
    float age = frac(time * 0.018 * (1 + kind) + hash2(cell + 7.7));
    float size = 0.44 * lerp(0.3, 1, pow(hash2(cell + 3.1), small));
    size *= smoothstep(0, 0.25, age) * smoothstep(1, 0.8, age);
    size *= kind < share ? 1 : 0;
    float2 middle = 0.5 + (0.5 - size) * (2 * float2(hash2(cell + 1.3), hash2(cell + 5.9)) - 1);
    float2 place = (cell + middle) / cells - offset;
    half clear = tex2Dlod(wiped, float4(place / float2(Aspect, 1), 0, 0)).r;
    size *= smoothstep(0.55, 0.05, clear - 0.35 * hash2(cell + 9.2) - sticky);
    float2 d = at - cell - middle;
    float r2 = dot(d, d) / max(size * size, 1e-4);
    return size > 0.02 ? dome(r2) * size / cells : 0;
}

float4 Height(float2 uv : TEXCOORD0) : COLOR0
{
    float2 p = uv * float2(Aspect, 1);
    // No drop is a perfect circle.
    float2 bent = p + 0.0022 * float2(sin(p.y * 61 + 3 * sin(p.x * 37)), sin(p.x * 67 + 3 * sin(p.y * 41)));
    half clear = tex2D(wiped, uv).r;

    float height = 0;
    height = max(height, stillDrops(bent, 0, 14, 0.40 * drops, 0.7, 0));
    height = max(height, stillDrops(bent, 0.31, 34, 0.26 * drops, 2, 0));
    height = max(height, stillDrops(bent, 0.73, 61, 0.18 * drops, 3, 0.1));
    // Beads stay in the track of a drop that ran down, and dry one after the other.
    height = max(height, stillDrops(bent, 0.17, 105, 0.22 * smoothstep(0.15, 0.7, clear), 0.7, 1));

    for (int i = 0; i < DROPS; i++)
    {
        float3 drop = runningDrop(i);
        float2 d = (bent - drop.xy) / drop.z;
        // Round below, with a tail above.
        d.y *= d.y < 0 ? 0.42 : 1;
        d.x *= d.y < 0 ? 1 - 0.45 * d.y : 1;
        height = max(height, dome(dot(d, d)) * drop.z);
    }
    return float4(height * 20, clear, 0, 1);
}
