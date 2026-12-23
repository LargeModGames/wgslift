// The light of the sky without clouds. Air scatters blue light and dust scatters all of it,
// on the way from the sun and on the way to the eye. Lengths are in kilometres here.
// The values of the air are those of S. Hillaire, "A scalable and production ready sky and
// atmosphere rendering technique".
#include "common.hlsli"
#include "sky.hlsli"

RWTexture2D<float4> result : register(u0);

static const float3 AirScatter = float3(0.005802, 0.013558, 0.033100);
static const float  DustScatter = 0.003996;
static const float3 Ozone = float3(0.000650, 0.001881, 0.000085) * 1.8;  // more than there is: it makes dusk pink

struct Air
{
    float air, dust, ozone;

    static Air at(float height)
    {
        Air a;
        a.air = exp(-height / 8);
        a.dust = exp(-height / 1.2);
        a.ozone = saturate(1 - abs(height - 25) / 15);
        return a;
    }

    float3 lost() { return AirScatter * air + 1.11 * DustScatter * dust + Ozone * ozone; }
};

// How much light of the sun reaches a height, for each height of the sun.
[numthreads(8, 8, 1)]
void Sunlight(uint3 id : SV_DispatchThreadID)
{
    float2 size;
    result.GetDimensions(size.x, size.y);
    float2 uv = id.xy / (size - 1);
    float height = Top * uv.y * uv.y, up = lerp(-0.12, 1, uv.x * uv.x);

    float r = Ground + height;
    float way = toSphere(r, up, Ground + Top), done = 0;
    float3 depth = 0;
    static const int Steps = 48;
    for (int i = 0; i < Steps; i++)
    {
        float next = way * pow((i + 1.0) / Steps, 2);
        float t = 0.5 * (done + next);
        depth += Air::at(max(0, sqrt(r * r + t * t + 2 * r * t * up) - Ground)).lost() * (next - done);
        done = next;
    }
    // The ground hides the sun, but not all of it at once.
    float horizon = -sqrt(1 - pow(Ground / r, 2));
    result[id.xy] = float4(exp(-depth) * smoothstep(-0.006, 0.006, up - horizon), 1);
}

[numthreads(8, 8, 1)]
void Clear(uint3 id : SV_DispatchThreadID)
{
    float2 size;
    result.GetDimensions(size.x, size.y);
    float3 d = skyDirection((id.xy + 0.5) / size), sun = sunDirection();
    float across = dot(d, sun);
    float airPhase = 3 / (16 * Pi) * (1 + across * across);
    float dustPhase = forwardPhase(across, 0.78);

    float r = Ground + 0.01;
    float way = toSphere(r, d.y, Ground + Top), done = 0;
    float3 light = 0, left = 1;
    static const int Steps = 40;
    for (int i = 0; i < Steps; i++)
    {
        float next = way * pow((i + 1.0) / Steps, 2);
        float t = 0.5 * (done + next), step = next - done;
        done = next;
        float3 place = float3(0, r, 0) + d * t;
        float far = length(place), height = max(0, far - Ground), up = dot(place, sun) / far;

        Air a = Air::at(height);
        float3 fromSun = sunlight(height, up);
        // Light that was scattered more than once comes from everywhere.
        float3 more = 0.028 * sunlight(height + 6, up + 0.06) + float3(0.0004, 0.0007, 0.0014);
        float3 scattered = AirScatter * a.air * (airPhase * fromSun + more)
            + DustScatter * a.dust * (dustPhase * fromSun + more);
        float3 through = exp(-a.lost() * step);
        light += left * scattered * (1 - through) / a.lost();
        left *= through;
    }
    result[id.xy] = float4(light, 1);
}
