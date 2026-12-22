// Follows the light of each pixel backwards, around a black hole that does not spin,
// and collects what the gas in the disk sends along that path.
#include "common.hlsli"

Texture2D<float4> clouds   : register(t0);
Texture2D<float4> spectrum : register(t1);
SamplerState linearWrap    : register(s0);
SamplerState linearClamp   : register(s1);
RWTexture2D<float4> light  : register(u0);  // from the gas, and the part of the sky that is left
RWTexture2D<float4> escape : register(u1);  // the direction to the sky, and 1 if the path gets there

static const uint  MaxSteps = 200;
static const float Far = 42;

struct Ray
{
    float3 position;
    float3 velocity;
    float  h2;  // the square of the angular momentum, which stays the same

    // Einstein's light paths, as a force in flat space: x'' = -3/2 h^2 x / r^5.
    float3 pull()
    {
        float r2 = dot(position, position);
        return -1.5 * h2 / (r2 * r2 * sqrt(r2)) * position;
    }

    // Velocity Verlet: two evaluations of the force would be one with a memory.
    void advance(float ds)
    {
        float3 before = pull();
        position += ds * (velocity + 0.5 * ds * before);
        velocity += 0.5 * ds * (before + pull());
    }
};

float thickness(float r) { return 0.02 + 0.017 * r; }

// Long steps far away, and short ones where the path crosses the thin disk.
float stepLength(Ray ray)
{
    float r = length(ray.position);
    float ds = 0.08 * r;
    if (r < outer + 1)
    {
        float height = thickness(length(ray.position.xz));
        float above = abs(ray.position.y) - 2.4 * height;
        float slope = max(abs(ray.velocity.y), 0.12);
        if (above < 0)
            ds = min(ds, 0.6 * height / slope);
        else if (ray.position.y * ray.velocity.y < 0)
            ds = min(ds, (above + 0.5 * height) / slope);
    }
    return ds;
}

// The gas turns faster near the hole, which would wind its pattern up without end. So two
// patterns take turns: each fades out before it is wound too far. Gives the density and how
// hot the strands are.
float2 pattern(float r, float angle, float omega, float y)
{
    static const float Period = 44;
    float2 sum = 0;
    [unroll] for (uint i = 0; i < 2; i++)
    {
        float age = frac(time * speed / Period + 0.5 * i);
        float turn = (angle - omega * (age + 0.7) * Period) / Tau + 0.37 * i;
        float strands = clouds.SampleLevel(linearWrap, float2(turn * 2, r * 0.31 + 0.5 * y), 0).x;
        float detail = clouds.SampleLevel(linearWrap, float2(turn * 5, r * 0.83 - 0.8 * y), 0).y;
        float puffs = clouds.SampleLevel(linearWrap, float2(turn * 3, r * 0.12 + 1.5 * y), 0).z;
        sum += (1 - abs(2 * age - 1)) * float2(0.62 * strands + 0.33 * detail + 0.45 * puffs, detail + strands - puffs);
    }
    return sum;
}

// What the gas at a point sends to the camera, and its density.
float4 gas(float3 p, float spin)
{
    float r = length(p.xz);
    float v = p.y / thickness(r);
    if (r < inner || r > outer || abs(v) > 2.4)
        return 0;

    float omega = sqrt(0.5 / (r * r * r));  // Kepler
    float edge = smoothstep(0, 0.5, r - inner) * pow(saturate((outer - r) / (0.62 * outer)), 1.3);
    float2 strands = pattern(r, atan2(p.z, p.x), omega, p.y);
    float density = 26 * pow(saturate(strands.x - 0.42), 2.1) * edge * exp(-v * v);

    // The profile of a thin disk, 1 in its hottest ring.
    float heat = pow(r / inner, -0.75) * pow(1 - sqrt(inner / (r + 0.06)), 0.25) / 0.488;
    heat *= 0.72 + 0.56 * strands.y;
    // Gravity takes energy from the light. The motion adds some on the side that comes closer.
    float shift = sqrt(1 - 1.5 / r) / (1 + omega * spin);
    float3 color = blackbody(spectrum, linearClamp, temperature * heat * shift);
    return float4(color * pow(heat, 4) * pow(shift, beaming), density);
}

[numthreads(8, 8, 1)]
void main(uint3 id : SV_DispatchThreadID)
{
    if (any(id.xy >= (uint2)resolution))
        return;

    // The place inside of the pixel is another one in each frame, for smooth edges.
    uint n = frame & 1023;
    float2 offset = frac(0.5 + n * float2(0.7548777, 0.5698403));
    float2 screen = ((id.xy + offset) * 2 - resolution) / resolution.x * float2(1, -1);
    // Where a step looks at the gas changes with the pixel and the frame, for no bands.
    float shuffle = frac(52.9829189 * frac(dot(id.xy, float2(0.06711056, 0.00583715))) + n * 0.6180340);

    Ray ray;
    ray.position = eye;
    ray.velocity = normalize(mul(float3(screen * zoom, 1), camera));
    float3 h = cross(ray.position, ray.velocity);
    ray.h2 = dot(h, h);

    float3 glowing = 0;
    float left = 1;
    float escaped = 0;
    [loop] for (uint i = 0; i < MaxSteps && left > 0.005; i++)
    {
        float r = length(ray.position);
        if (r < 1.01)
        {
            left = 0;  // The path ends in the hole: no light comes from there.
            break;
        }
        if (r > Far && dot(ray.position, ray.velocity) > 0)
        {
            escaped = 1;
            break;
        }
        float ds = stepLength(ray);
        float3 before = ray.position;
        ray.advance(ds);

        float4 found = gas(lerp(before, ray.position, frac(shuffle + i * 0.7548777)), h.y);
        float covered = 1 - exp(-found.a * ds);
        glowing += left * covered * found.rgb;
        left *= 1 - 0.94 * covered;
    }
    light[id.xy] = float4(glowing, left * escaped);
    escape[id.xy] = float4(normalize(ray.velocity), escaped);
}
