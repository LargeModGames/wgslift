// Written like an effect of 2004: pixel shaders of model 3 with constants in registers.
float4 resolution : register(c0);  // width, height, 1 / width, 1 / height
float  time       : register(c1);
float2 mouse      : register(c2);
float  mouseDown  : register(c3);

float hash(float n) { return frac(sin(n * 91.3458) * 47453.5453); }
float hash2(float2 p) { return frac(sin(dot(p, float2(127.1, 311.7))) * 43758.5453); }

// Places are in units of the height of the picture, so that drops are round.
static const float Aspect = 16.0 / 9.0;
#define DROPS 16

// A drop that runs down the glass: its place and its size. It sticks and slips, and starts
// again at the top at another place.
float3 runningDrop(int i)
{
    float way = time * lerp(0.035, 0.085, hash(i + 0.5)) + hash(i) * 7;
    float run = floor(way);
    float at = way - run;
    float stops = 2 + floor(3 * hash(i + run * 3.1));
    float fall = at - sin(6.2831853 * stops * at) / (6.2831853 * stops);
    float2 place = float2(Aspect * hash(i * 1.7 + run * 5.3), -0.08 + 1.2 * fall);
    place.x += 0.012 * sin(place.y * 17 + i) + 0.006 * sin(place.y * 41 + i * 2);
    return float3(place, lerp(0.014, 0.030, hash(i + run * 1.9)));
}
