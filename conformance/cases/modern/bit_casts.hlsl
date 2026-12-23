//! pixel 32x32
//! input TEXCOORD0: u(-100,100) v(0,1)
//! uniform one: uint = 0x3f800000
cbuffer Settings { uint one; };
float4 main(float4 pos : SV_Position, float2 p : TEXCOORD0) : SV_Target {
    uint bits = asuint(p.x);
    return float4(bits >> 31, (bits >> 23) & 255, asfloat(one + (bits & 0x7fffff)),
                  asfloat(asint(p.y) ^ 0x80000000));
}
