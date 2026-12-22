// Two substances on a grid. U comes in everywhere, V eats U and makes more V, and V decays:
// the model of Gray and Scott. These few lines make all the branches.
#include "common.hlsli"

Texture2D<float4>   before : register(t0);  // U, V and the age of the coral
RWTexture2D<float4> after  : register(u0);

float random(float2 p) { return frac(sin(dot(p, float2(12.9898, 78.233))) * 43758.5453); }

// Runs once: a few drops of V along a curve.
[numthreads(8, 8, 1)]
void Seed(uint3 id : SV_DispatchThreadID)
{
    float2 size;
    after.GetDimensions(size.x, size.y);
    float2 place = toFloor((id.xy + 0.5) / size);
    float v = 0;
    [unroll] for (int i = 0; i < 9; i++)
    {
        float t = i / 8.0;
        float2 drop = float2(lerp(-1.25, 1.15, t), 0.42 * sin(t * 5.2 + 0.6))
            + 0.22 * (float2(random(i), random(i + 0.5)) - 0.5);
        v = max(v, smoothstep(0.045, 0.02, length(place - drop) * (0.8 + 0.5 * random(i + 0.25))));
    }
    after[id.xy] = float4(1 - 0.5 * v, 0.4 * v, 0, 0);
}

[numthreads(8, 8, 1)]
void Step(uint3 id : SV_DispatchThreadID)
{
    uint2 size;
    before.GetDimensions(size.x, size.y);

    // How much more there is around this cell than in it. The grid repeats at its edges.
    float4 here = before[id.xy];
    float2 around = -here.xy;
    [unroll] for (int y = -1; y <= 1; y++)
        [unroll] for (int x = -1; x <= 1; x++)
            if (x != 0 || y != 0)
                around += (x == 0 || y == 0 ? 0.2 : 0.05) * before[(id.xy + size + uint2(x, y)) % size].xy;

    float u = here.x, v = here.y, age = here.z;
    float2 place = toFloor((id.xy + 0.5) / size);

    // The water differs from place to place, and so does the coral. Old coral dies in the
    // end, and new coral grows there.
    float current = sin(place.x * 1.7 + 0.8) * sin(place.y * 2.3 - 0.4 + place.x);
    float decay = kill + 0.0012 * current + 0.004 * smoothstep(0.93, 1, age);
    float eaten = u * v * v;
    u += 1.0 * around.x - eaten + feed * (1 - u);
    v += 0.5 * around.y + eaten - (feed + decay) * v;
    age = v > 0.12 ? lerp(age, 1, 0.00022) : age * 0.996;

    // The pointer drops V where its ray meets the floor.
    float3 ray = through(mouse);
    float2 target = eye.xz - ray.xz * eye.y / ray.y;
    if (mouseDown && ray.y < 0)
        v = max(v, 0.45 * smoothstep(0.05, 0.02, distance(place, target)));

    after[id.xy] = float4(saturate(u), saturate(v), age, 0);
}
