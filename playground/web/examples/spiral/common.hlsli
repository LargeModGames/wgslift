// What all files share. The galaxy lies in the plane y = 0, and most of it is inside of
// the radius 1.5.
static const float Pi = 3.14159265, Tau = 6.28318531;

cbuffer Frame : register(b0)
{
    row_major float3x3 camera;  // rows: right, up, forward
    float3 eye;
    float  zoom;                // the tangent of half the angle of view
    float2 resolution;
    float  time;
};

cbuffer Galaxy : register(b1)
{
    int   arms = 2;
    float winding = 16;         // degrees: how steep the arms leave the core
    float dusty = 1;
    float young = 1;            // the light of the young blue stars
    float turning = 1;
};

cbuffer Look : register(b2)
{
    float exposure = 1;
    float glow = 0.14;
};

Texture2D<float4> noises : register(t8);
SamplerState linearClamp : register(s0);
SamplerState linearWrap  : register(s1);

// The arms are waves, and not things: stars move through them, as cars through a traffic
// jam. The waves turn slower than the stars inside, and all at the same speed.
float phaseOf(float2 place, float r)
{
    float angle = atan2(place.y, place.x);
    return arms * (angle + log(max(r, 0.02)) / tan(radians(winding)) + 0.05 * turning * time);
}

// Noise in long threads along the arms.
float4 threads(float2 place, float r, float2 scale)
{
    float along = (atan2(place.y, place.x) + log(max(r, 0.02)) / tan(radians(winding)) + 0.05 * turning * time) / Tau;
    return noises.SampleLevel(linearWrap, float2(along * scale.x, log(max(r, 0.02)) * scale.y), 0);
}

// How much dust lies above and below a place. It gathers at the inner side of an arm.
float dustAt(float2 place)
{
    float r = length(place);
    float arm = 0.5 + 0.5 * cos(phaseOf(place, r) + 0.95);
    float4 wide = threads(place, r, float2(2, 0.9)), fine = threads(place, r, float2(7, 3.1));
    float4 small = noises.SampleLevel(linearWrap, place * 3.1 + 0.16 * wide.xy, 0);
    // Where a noise crosses its middle value, it draws a thin line.
    float2 lines = pow(1 - abs(2 * float2(fine.x, small.y) - 1), float2(9, 12));
    float dust = pow(arm, 4) * (0.5 + 2.4 * pow(small.z, 2)) * smoothstep(0.25, 0.6, wide.y);
    dust += (0.4 + 0.6 * arm) * (1.1 * lines.x * wide.z + 1.0 * lines.y * wide.w);
    return 3.4 * dusty * dust * smoothstep(0.06, 0.2, r) * exp(-1.7 * max(0, r - 0.35));
}
