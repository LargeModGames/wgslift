//! dialect d3d9
//! # A shader may write to a uniform; the write lasts for one pixel.
//! pixel 16x16
//! uniform q: float4 = 1 2 3 4
//! fxc legacy
float4 q;
void bump(float x) { q.y += x; }
float4 main(float2 p : TEXCOORD0) : COLOR0 {
    bump(p.x);
    bump(p.y);
    q.z *= q.y;
    return q;
}
