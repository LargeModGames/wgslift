// A number from 0 to 1 for each cell.
float hash(uint2 cell) {
    uint n = cell.x * 1597334677u ^ cell.y * 3812015801u;
    n = (n ^ (n >> 15)) * 2246822519u;
    return float(n >> 8) / 16777216.0;
}
