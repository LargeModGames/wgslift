// What all files share. y is up, z is ahead, and lengths are in metres.
static const float Pi = 3.14159265, Tau = 6.28318531;
static const float Gravity = 9.81;

// The sea is the sum of three square pieces that repeat, each with its own lengths of
// waves. `Edges` are the wave numbers where one piece ends and the next one starts.
#define PIECES 3
#define SIZE 256
static const float Side[PIECES] = { 460, 61, 8.3 };
static const float Edges[PIECES + 1] = { 0.001, 0.62, 4.5, 90 };

cbuffer Frame : register(b0)
{
    row_major float3x3 camera;  // rows: right, up, forward
    float3 eye;
    float  zoom;                // the tangent of half the angle of view
    float2 resolution;
    float  time;
    float  delta;
};

cbuffer Sea : register(b1)
{
    float wind = 12;            // metres in a second
    float fetch = 250;          // kilometres that the wind blew over the water
    float swell = 0.7;          // how much the long waves keep one direction
    float choppy = 1.15;        // how sharp the crests are
    float foamy = 0.5;
};

cbuffer Look : register(b2)
{
    float sunHeight = 1.7;      // degrees
    float sunSide = -7;
    float cloudy = 0.5;
    float haze = 14;            // kilometres
    float exposure = 0.6;
    float glow = 0.12;
};

float3 sunDirection()
{
    float2 angle = radians(float2(sunSide, sunHeight));
    return float3(sin(angle.x) * cos(angle.y), sin(angle.y), cos(angle.x) * cos(angle.y));
}
