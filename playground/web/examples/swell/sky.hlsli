// The sky as a table of directions, and its clouds.
Texture2D<float4> sunlightTable : register(t8);
Texture2D<float4> clear         : register(t9);
Texture2D<float4> noises        : register(t10);
SamplerState linearClamp : register(s0);
SamplerState linearSky   : register(s1);  // repeats around, and ends above and below
SamplerState linearWrap  : register(s2);

static const float Ground = 6360, Top = 60;  // kilometres
static const float SunLight = 20;

// The way to a sphere around the earth, from a distance to its middle.
float toSphere(float r, float up, float radius)
{
    return -r * up + sqrt(max(0, r * r * (up * up - 1) + radius * radius));
}

float3 sunlight(float height, float up)
{
    float2 uv = float2(sqrt(saturate((up + 0.12) / 1.12)), sqrt(saturate(height / Top)));
    float2 size;
    sunlightTable.GetDimensions(size.x, size.y);
    return SunLight * sunlightTable.SampleLevel(linearClamp, (uv * (size - 1) + 0.5) / size, 0).rgb;
}

// Most of the light goes on in nearly the same direction.
float forwardPhase(float across, float g)
{
    return (1 - g * g) / (4 * Pi * pow(1 + g * g - 2 * g * across, 1.5));
}

// Half of the table is for the lowest part of the sky.
float2 skyUv(float3 d) { return float2(atan2(d.x, d.z) / Tau, sqrt(asin(saturate(d.y)) * 2 / Pi)); }

float3 skyDirection(float2 uv)
{
    float2 angle = float2(Tau * uv.x, 0.5 * Pi * uv.y * uv.y);
    return float3(sin(angle.x) * cos(angle.y), sin(angle.y), cos(angle.x) * cos(angle.y));
}

// How thick the clouds are at a place, in kilometres.
float thickness(float2 place, float level)
{
    place += float2(0.010, 0.004) * time;
    float2 along = float2(dot(place, float2(0.94, 0.34)), dot(place, float2(-0.34, 0.94)));
    float4 wide = noises.SampleLevel(linearWrap, along * float2(1, 1.7) / 260, level - 2);
    float2 bent = along + 14 * (wide.xy - 0.5);
    float rows = noises.SampleLevel(linearWrap, bent * float2(1, 3.2) / 120, level).z;
    float fine = noises.SampleLevel(linearWrap, bent * float2(1, 2) / 34, level + 1.5).w;
    float sum = 0.55 * wide.z + 0.45 * rows + 0.30 * (fine - 0.5);
    return 1.3 * pow(saturate((sum - lerp(0.80, 0.30, cloudy)) * 2.8), 1.6);
}

// Thin clouds 6 km up. rgb is their light, and a is what comes through them.
float4 clouds(float3 d, float blur)
{
    static const float Height = 6;
    float way = toSphere(Ground, d.y, Ground + Height);
    float2 place = d.xz * way;
    float level = log2(max(1, blur * way / max(d.y, 0.02) / 0.25));
    float here = thickness(place, level);

    float3 sun = sunDirection();
    float shade = thickness(place + normalize(sun.xz) * 7, level) + here;
    float across = dot(d, sun);
    float phase = 0.5 * forwardPhase(across, 0.75) + 0.35 * forwardPhase(across, 0.2);
    float3 above = clear.SampleLevel(linearSky, float2(0, 0.95), 0).rgb;
    float3 light = sunlight(1.5, sun.y + 0.012) * (phase * exp(-1.6 * shade) + 0.03 * exp(-0.5 * shade)) + 0.7 * above;

    float left = exp(-2.4 * here);
    float3 behind = clear.SampleLevel(linearSky, skyUv(d), 0).rgb;
    float seen = exp(-way / 170);  // the air in front of them
    return float4(lerp(behind, light, seen) * (1 - left), left);
}
