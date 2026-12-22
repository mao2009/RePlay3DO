/* Synthetic candidate: same matrix multiply with every identifier renamed. */
void matrix_product(const int left[3][3], const int right[3][3], int result[3][3])
{
    int i, j, k;
    for (i = 0; i < 3; i++) {
        for (j = 0; j < 3; j++) {
            int sum = 0;
            for (k = 0; k < 3; k++) {
                sum += left[i][k] * right[k][j];
            }
            result[i][j] = sum;
        }
    }
}
