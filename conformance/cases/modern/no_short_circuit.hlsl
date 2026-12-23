//! # HLSL 2018 and FXC evaluate both sides of && and ||.
//! pixel 16x16
//! hlsl 2018
static int calls;
bool count(bool value) { calls++; return value; }
float4 main(float4 pos : SV_Position) : SV_Target {
    calls = 0;
    bool a = pos.x > 8 && count(pos.y > 8);
    bool b = pos.x > 4 || count(pos.y > 4);
    return float4(a, b, calls, 1);
}
