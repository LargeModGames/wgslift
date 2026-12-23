//! # Matrices in structured buffers are column major unless the shader says row_major.
//! compute 1
//! buffer rows: float4[8] = index(1,1)
//! buffer columns: float4[8] = index(1,1)
//! output result: float4[16] = 0
struct Row { row_major float4x4 m; };
struct Column { float4x4 m; };
StructuredBuffer<Row> rows;
StructuredBuffer<Column> columns;
RWStructuredBuffer<float4> result;
[numthreads(8, 1, 1)]
void main(uint i : SV_DispatchThreadID) {
    float4 v = float4(1, 2, 3, i);
    result[i] = mul(rows[i & 1].m, v);
    result[i + 8] = mul(columns[i & 1].m, v);
}
