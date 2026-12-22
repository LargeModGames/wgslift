// The colony lies on a floor of 2 units in depth and 2 x 16 / 9 in width, and it repeats
// beyond that. y is up.
cbuffer Frame : register(b0)
{
    float2 resolution;
    float  time;
    float  delta;               // 0 while the picture is paused
    row_major float3x3 camera;  // right, up and forward
    float3 eye;
    float  zoom;
    float2 mouse;
    uint   mouseDown;
    uint   frame;
    uint   framesStill;         // since the camera or a value changed
};

cbuffer Look : register(b1)
{
    float feed = 0.0545;
    float kill = 0.0620;
    float height = 0.085;
    float sun = 24;             // degrees above the floor
    float focus = 1;
    float life = 11;            // seconds that coral lives
    float rest = 5;             // and seconds without it
};

static const float  Pi = 3.14159265;
static const float2 Floor = float2(32.0 / 9.0, 2);

float2 toFloor(float2 uv) { return (uv - 0.5) * Floor; }
float2 toUv(float2 place) { return place / Floor + 0.5; }

// The direction from the camera through a place in the picture, 0 to 1.
float3 through(float2 screen)
{
    float2 p = (screen * 2 - 1) * float2(1, -resolution.y / resolution.x) * zoom;
    return normalize(mul(float3(p, 1), camera));
}
