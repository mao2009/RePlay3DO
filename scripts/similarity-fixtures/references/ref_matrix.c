/* Synthetic reference: 3x3 integer matrix multiply. */
void mat3_mul(const int a[3][3], const int b[3][3], int out[3][3])
{
    int row, col, inner;
    for (row = 0; row < 3; row++) {
        for (col = 0; col < 3; col++) {
            int acc = 0;
            for (inner = 0; inner < 3; inner++) {
                acc += a[row][inner] * b[inner][col];
            }
            out[row][col] = acc;
        }
    }
}
