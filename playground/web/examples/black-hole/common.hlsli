// The unit of length is the Schwarzschild radius: the horizon is a sphere of radius 1,
// and light can circle at 1.5.
cbuffer Frame : register(b0)
{
    float2 resolution;
    float  time;
    float  delta;               // 0 while the picture is paused
    row_major float3x3 camera;  // right, up and forward
    float3 eye;
    float  zoom;
    uint   frame;
    uint   framesStill;         // since the camera or a value changed
};

cbuffer Look : register(b1)
{
    float temperature = 3500;   // of the hottest ring, in kelvin
    float beaming = 2.5;        // 4 is the full effect
    float speed = 1.5;
    float inner = 3;            // the last stable orbit
    float outer = 12;
    float exposure = 1.7;
    float glow = 0.16;
};

static const float Tau = 6.2831853;
static const float HottestSpectrum = 20000;

// The colour of a black body, with a luminance of 1.
float3 blackbody(Texture2D<float4> spectrum, SamplerState linearClamp, float kelvin)
{
    return spectrum.SampleLevel(linearClamp, float2(kelvin / HottestSpectrum, 0.5), 0).rgb;
}
