//! # A constant NaN is a value that a shader can store and test, so its bits stay.
//! pixel 8x2
//! tolerance exact
static const float NONE = asfloat(0xffffffffu);
float4 main(float4 pos : SV_Position) : SV_Target {
    float4 values = float4(NONE, asfloat(0x7f800001u), asfloat(0xff812345u), asfloat(-2u));
    if (pos.x > 4) values = pos;
    uint4 bits = asuint(values);
    return pos.y > 1 ? float4(bits >> 16) : float4(bits & 0xffff);
}
