//! # Wave and quad functions, with the lane count of the device.
//! compute 1
//! reference d3d12
//! output ints: uint4[512] = 0
//! output floats: float4[128] = 0
RWStructuredBuffer<uint4> ints;
RWStructuredBuffer<float4> floats;
[numthreads(64, 1, 1)]
void main(uint3 id : SV_DispatchThreadID) {
    uint i = id.x;
    float x = i * 0.5;
    bool odd = i & 1;
    ints[i * 8 + 0] = uint4(WaveGetLaneCount(), WaveGetLaneIndex(), WaveIsFirstLane(), WaveActiveCountBits(odd));
    ints[i * 8 + 1] = WaveActiveBallot(odd);
    ints[i * 8 + 2] = uint4(WavePrefixCountBits(odd), WaveActiveAnyTrue(i == 3), WaveActiveAllTrue(i < 60), WaveActiveSum(i));
    ints[i * 8 + 3] = uint4(WaveReadLaneAt(i, (i + 1) % WaveGetLaneCount()), WaveReadLaneFirst(i), WaveActiveMin(i), WaveActiveMax(i));
    ints[i * 8 + 4] = uint4(WaveActiveBitAnd(i), WaveActiveBitOr(i), WaveActiveBitXor(i), WavePrefixSum(i));
    ints[i * 8 + 5] = uint4(WaveActiveAllEqual(uint3(7, i, 2)), WaveReadLaneAt(odd, 1));
    ints[i * 8 + 6] = uint4(QuadReadAcrossX(i), QuadReadAcrossY(i), QuadReadAcrossDiagonal(i), QuadReadLaneAt(i, 2));
    if (i % 3 == 1) {
        ints[i * 8 + 7] = uint4(WaveActiveSum(1), WavePrefixSum(1), WaveIsFirstLane(), WaveReadLaneFirst(i));
    }
    float2x2 m = { x, 1, 2, i };
    floats[i * 2 + 0] = float4(WaveActiveSum(x), WavePrefixProduct(1 + (i == 5)), WaveActiveProduct(1.0 + odd * 0.125), WaveActiveMax(-x));
    floats[i * 2 + 1] = (float4)WaveActiveSum(m);
}
