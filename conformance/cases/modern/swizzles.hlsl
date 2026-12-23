//! pixel 16x16
//! uniform c: float4 = 1 2 3 4
cbuffer Settings { float4 c; };
float4 main(float4 pos : SV_Position, float2 p : TEXCOORD0) : SV_Target {
    float4 v = c.wzyx;
    v.yw = p;
    v.zx *= v.xz;
    v.rgb = v.bgr + p.xxy;
    float3 t = v.xxx;
    t.zy = c.rg;
    float one = 3;
    return float4(t.zyx, v.w).yzwx + v + one.xxxx;
}
