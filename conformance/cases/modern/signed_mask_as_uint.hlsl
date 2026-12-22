//! # The operands of & are int; only the result becomes uint.
//! pixel 16x16
float4 main(float4 pos : SV_Position) : SV_Target {
    int i = int(pos.x) - 8;
    uint u = (uint)(i & 255);
    float table[4] = { 1, 2, 3, 4 };
    return float4(u, table[i & 3], (uint)(i | 1) >> 24, (uint)(i + 1) & 7);
}
