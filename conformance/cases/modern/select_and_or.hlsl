//! pixel 32x32
//! reference d3d12
//! input TEXCOORD0: u(-4,4) v(-4,4)
//! tolerance ulp=4
float4 main(float4 pos : SV_Position, float2 p : TEXCOORD0) : SV_Target {
    int2 i = int2(p);
    float2x2 m = select(float2x2(p, i) > 0.5, float2x2(p, p.yx), 7);
    float4 one = select(and(p.x > 0, p.y > 0), float4(p, i), i.xyxy);
    float2 each = select(i, p, float2(1, -1)) + select(or(p > 1, i.yx), 0.25, p.yx);
    return one + float4(m[0] * 2 + m[1], each);
}
