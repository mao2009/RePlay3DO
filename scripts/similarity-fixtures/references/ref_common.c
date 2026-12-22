/* Synthetic reference: ordinary linear scan, the kind of shape that recurs
   in unrelated code. */
int find_first_negative(const int *values, int count)
{
    int index;
    for (index = 0; index < count; index++) {
        if (values[index] < 0) {
            return index;
        }
    }
    return -1;
}
