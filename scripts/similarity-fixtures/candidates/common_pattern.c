/* Synthetic candidate: a generic scan loop that is not a port. */
int count_positive(const int *values, int count)
{
    int index;
    int total = 0;
    for (index = 0; index < count; index++) {
        if (values[index] > 0) {
            total++;
        }
    }
    return total;
}
