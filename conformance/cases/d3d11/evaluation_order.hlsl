//! # FXC finds the target of an assignment first, and runs both sides of `&&` and `?:`.
//! compute 1
//! hlsl 2018
//! reference d3d11
//! buffer start: int[2] = 1 2
//! output result: int[12] = 0
StructuredBuffer<int> start : register(t0);
RWStructuredBuffer<int> result : register(u0);
static int calls = 0;
int next() { return ++calls; }
bool yes() { calls += 10; return true; }

[numthreads(1, 1, 1)]
void main()
{
    int values[4] = { 0, 0, 0, 0 };
    int i = start[0];
    values[i] = i++;
    result[0] = values[1] * 10 + values[2];
    result[1] = i;
    int a = next() - next() * 10;
    result[2] = a;
    bool b = start[0] > 5 && yes();
    result[3] = calls * 10 + b;
    int c = start[1] > 0 ? next() : next();
    result[4] = c * 100 + calls;
    int x = 3;
    x += x++ + ++x;
    result[5] = x;
    int y = 2;
    int z = y + (y = 5) + y;
    result[6] = z;
    values[next() & 3] += 7;
    result[7] = values[0] * 1000 + values[1] * 100 + values[2] * 10 + values[3];
    result[8] = calls;
    int2 v = int2(1, 2);
    v = v.yx + v++;
    result[9] = v.x * 10 + v.y;
    result[10] = (i = 4, i + 1);
    result[11] = i;
}
