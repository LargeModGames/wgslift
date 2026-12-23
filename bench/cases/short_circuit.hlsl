//! # In HLSL 2021, && and || skip the second operand
//! # https://github.com/microsoft/DirectXShaderCompiler/wiki/HLSL-2021
//! # FXC follows older rules, so only Direct3D 12 with DXC is the reference.
//! compute 1
//! reference d3d12
//! output result: int[8] = 0
RWStructuredBuffer<int> result : register(u0);
static int calls = 0;
bool touch(bool value) { calls++; return value; }
[numthreads(8, 1, 1)]
void main(uint i : SV_GroupIndex) {
    bool odd = (i & 1) != 0;
    bool a = odd && touch(true);
    bool b = odd || touch(false);
    int c = i > 3 ? 100 : 200;
    result[i] = calls * 10 + (a ? 1 : 0) + (b ? 2 : 0) + c;
}
