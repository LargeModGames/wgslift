//! pixel 32x32
float4 main(float4 pos : SV_Position) : SV_Target {
    uint x = uint(pos.x) * 77777u + uint(pos.y) * 123u;
    int s = int(pos.x) * 9999 - 150000;
    return float4(countbits(x), reversebits(x) >> 12, firstbithigh(x), firstbitlow(s));
}
