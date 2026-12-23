//! # The value of an assignment runs before its target, as in DXC.
//! reference d3d12
//! compute 4
//! buffer source: int[64] = random(9,-50,50)
//! output result: int4[64] = 0
//! output slots: int[256] = 0
StructuredBuffer<int> source : register(t0);
RWStructuredBuffer<int4> result : register(u0);
RWStructuredBuffer<int> slots : register(u1);
static int counter;
int next() { return ++counter; }
int bump(inout int x) { x += 2; return x * 10; }

[numthreads(16, 1, 1)]
void main(uint3 id : SV_DispatchThreadID) {
    counter = source[id.x];
    int base = int(id.x) * 4;
    int i = 0;
    slots[base + i] = i = 1;
    slots[base + i++] = i * 100;
    slots[base + i] += next() * i;
    int values[4] = { 1, 2, 3, 4 };
    int k = 0;
    values[k] = bump(k);
    values[k] += k++;
    result[id.x] = int4(values[0] + values[1] * 1000, values[2], values[3], counter + k * 100);
}
