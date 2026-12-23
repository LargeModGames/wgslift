//! pixel 4x4
//! uniform k: float4 = 1 2 3 4
//! input TEXCOORD0: u(0,4) v(0,4) u(-2,2) v(1,-1)
// Only the overload that the call names writes its argument.
cbuffer C {
    float4 k;
};
float f(float2 v) {
    return v.x + v.y;
}
float f(out int v) {
    v = 7;
    return 0.5;
}
float4 main(float4 pos : SV_Position, float4 p : TEXCOORD0) : SV_Target {
    int a;
    float b = f(a);
    return float4(f(k.zz), a, b, 0);
}
