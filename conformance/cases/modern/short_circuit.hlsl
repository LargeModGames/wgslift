//! # HLSL 2021 does not evaluate the right side when the left side decides. FXC
//! # and HLSL 2018 evaluate both sides.
//! pixel 16x16
//! reference d3d12
//! hlsl 2021
static int calls;
bool count(bool value) { calls++; return value; }
float4 main(float4 pos : SV_Position) : SV_Target {
    calls = 0;
    bool a = pos.x > 8 && count(pos.y > 8);
    bool b = pos.x > 4 || count(pos.y > 4);
    return float4(a, b, calls, 1);
}
