//! # Minimum-precision members of a constant buffer between 32-bit ones, as DXC and FXC place them.
//! pixel 4x4 targets=2
//! uniform a: float = 1
//! uniform b: float = 2
//! uniform c: float2 = 3 4
//! uniform d: float = 5
//! uniform e: float3 = 6 7 8
//! uniform f: float = 9
//! uniform g: float2 = 10 11
cbuffer Values : register(b0) {
    float a;
    min16float b;
    min16float2 c;
    float d;
    min16float3 e;
    float f;
    float2 g;
};
struct Targets {
    float4 first : SV_Target0;
    float4 second : SV_Target1;
};
Targets main(float4 position : SV_Position) {
    Targets t;
    t.first = float4(a, b, c);
    t.second = float4(d + e.x, e.y * f, e.z, g.x - g.y);
    return t;
}
