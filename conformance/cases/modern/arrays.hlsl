//! pixel 16x16
//! input TEXCOORD0: u(0,4) v(0,4)
static const float2 table[4] = { { 0.5, 1 }, { -1, 2 }, { 2, 3 }, { 8, 4 } };
struct Item { float v; int3 k; };
float4 main(float4 pos : SV_Position, float2 p : TEXCOORD0) : SV_Target {
    float values[4];
    Item items[2][2];
    for (int i = 0; i < 4; i++) {
        values[i] = table[3 - i].x * p.y;
        items[i / 2][i % 2].v = i * p.x;
        items[i / 2][i % 2].k = int3(i, i + 1, i + 2);
    }
    Item copy = items[1][int(p.x) % 2];
    return float4(values[int(p.x)], table[int(p.y)].y, copy.v, copy.k.z);
}
