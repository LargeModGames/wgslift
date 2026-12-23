//! dialect d3d9
//! pixel 16x16
//! input TEXCOORD0: u(-2,2) v(-2,2)
//! uniform on: bool = true
//! uniform off: bool = false
bool on;
bool off;
float grade(float x) {
    if (x < -1) return 1;
    if (x < 0) return 2;
    return x > 1 ? 4 : 3;
}
float4 main(float2 p : TEXCOORD0) : COLOR0 {
    float4 r = 0;
    if (on && !off) r.x = grade(p.x);
    else r.x = 9;
    r.y = (p.x > 0 || p.y > 0) ? grade(p.y) : -1;
    r.zw = p > 0 ? p : -p * 10;
    return r;
}
